//! Property schemas from C: `rfSetPropertySchema` builds the same
//! `PropertySchema` the Rust builders make and keeps it in the `Ui`.

use crate::generated::*;
use crate::{fail, guard, owner_ui, str_arg};
use renderfi::schema::{Category, Field, FieldKind, PropValue, PropertySchema};
use std::ffi::c_char;

/// A field value of `kind` from an RfValue. `Ok(None)`: a NULL value.
pub(crate) fn field_value(kind: FieldKind, v: &RfValue) -> Result<Option<PropValue>, ()> {
    let n = kind.components();
    Ok(Some(match (kind, v.r#type) {
        (_, RF_VALUE_TYPE_NULL) => return Ok(None),
        (FieldKind::Number | FieldKind::Angle, RF_VALUE_TYPE_FLOAT) => PropValue::Number(v.number[0]),
        (FieldKind::Number | FieldKind::Angle, RF_VALUE_TYPE_INT) => PropValue::Number(v.integer as f64),
        (FieldKind::Int, RF_VALUE_TYPE_INT) => PropValue::Int(v.integer),
        (FieldKind::Int, RF_VALUE_TYPE_FLOAT) => PropValue::Int(v.number[0].round() as i64),
        (FieldKind::Bool, RF_VALUE_TYPE_BOOL) => PropValue::Bool(v.integer != 0),
        (FieldKind::Color, RF_VALUE_TYPE_COLOR | RF_VALUE_TYPE_INT) => PropValue::Color(v.integer as u32),
        (FieldKind::Enum | FieldKind::Text | FieldKind::Path, RF_VALUE_TYPE_STRING) => PropValue::Text(unsafe { str_arg(v.string, v.stringLength) }.ok_or(())?.to_string()),
        (FieldKind::Vec2 | FieldKind::Vec3 | FieldKind::Vec4, RF_VALUE_TYPE_EDGES) => PropValue::from_components(&v.number[..n]).ok_or(())?,
        _ => return Err(()),
    }))
}

/// The field a C description stands for, with the title of its category
/// and the id of its parent group.
fn field_from_c(d: &RfPropertyField) -> Result<(Field, String, String), &'static str> {
    if d.sType != RF_STRUCTURE_TYPE_PROPERTY_FIELD {
        return Err("rfSetPropertySchema: RfPropertyField.sType must be RF_STRUCTURE_TYPE_PROPERTY_FIELD");
    }
    let text = |p: *const c_char, n: usize| unsafe { str_arg(p, n) }.ok_or("rfSetPropertySchema: strings must be UTF-8");
    let (id, label) = (text(d.id, d.idLength)?, text(d.label, d.labelLength)?);
    if id.is_empty() {
        return Err("rfSetPropertySchema: a field needs an id");
    }
    let mut f = match d.kind {
        RF_PROPERTY_FIELD_NUMBER => Field::number(id, label),
        RF_PROPERTY_FIELD_INT => Field::int(id, label),
        RF_PROPERTY_FIELD_BOOL => Field::bool(id, label),
        RF_PROPERTY_FIELD_ENUM => Field::choice(id, label, &[]),
        RF_PROPERTY_FIELD_COLOR => Field::color(id, label),
        RF_PROPERTY_FIELD_TEXT => Field::text(id, label),
        RF_PROPERTY_FIELD_VEC2 => Field::vec2(id, label),
        RF_PROPERTY_FIELD_VEC3 => Field::vec3(id, label),
        RF_PROPERTY_FIELD_VEC4 => Field::vec4(id, label),
        RF_PROPERTY_FIELD_ANGLE => Field::angle(id, label),
        RF_PROPERTY_FIELD_PATH => Field::path(id, label),
        RF_PROPERTY_FIELD_GROUP => Field::group(id, label, Vec::new()),
        _ => return Err("rfSetPropertySchema: unknown field kind"),
    };
    f.label_key = text(d.labelKey, d.labelKeyLength)?.to_string();
    f.unit = text(d.unit, d.unitLength)?.to_string();
    f.doc = text(d.doc, d.docLength)?.to_string();
    f.editor = text(d.editor, d.editorLength)?.to_string();
    if d.minValue < d.maxValue {
        (f.min, f.max) = (d.minValue, d.maxValue);
    }
    if d.step > 0.0 {
        f.step = d.step;
    }
    if d.precision >= 0 {
        f.precision = d.precision as u32;
    }
    f.options = text(d.options, d.optionsLength)?
        .split('|')
        .filter(|o| !o.is_empty())
        .map(|o| {
            let (value, label) = o.split_once('=').unwrap_or((o, o));
            (value.trim().to_string(), label.trim().to_string())
        })
        .collect();
    f.read_only = d.flags & RF_PROPERTY_FIELD_READ_ONLY_BIT != 0;
    f.hidden = d.flags & RF_PROPERTY_FIELD_HIDDEN_BIT != 0;
    f.slider = d.flags & RF_PROPERTY_FIELD_SLIDER_BIT != 0;
    f.inline = d.flags & RF_PROPERTY_FIELD_INLINE_BIT != 0;
    f.default = field_value(f.kind, &d.defaultValue).map_err(|_| "rfSetPropertySchema: a default value does not fit its field's kind")?;
    let when = text(d.visibleWhen, d.visibleWhenLength)?;
    if !when.is_empty() {
        // the other field's kind is not known here: take the value as it is given
        let v = &d.visibleValue;
        let equals = match v.r#type {
            RF_VALUE_TYPE_BOOL => PropValue::Bool(v.integer != 0),
            RF_VALUE_TYPE_INT => PropValue::Int(v.integer),
            RF_VALUE_TYPE_FLOAT => PropValue::Number(v.number[0]),
            RF_VALUE_TYPE_COLOR => PropValue::Color(v.integer as u32),
            RF_VALUE_TYPE_STRING => PropValue::Text(text(v.string, v.stringLength)?.to_string()),
            _ => return Err("rfSetPropertySchema: visibleValue must be a BOOL, INT, FLOAT, COLOR or STRING"),
        };
        f = f.visible_when(when, equals);
    }
    Ok((f, text(d.category, d.categoryLength)?.to_string(), text(d.parent, d.parentLength)?.to_string()))
}

/// The group with this id, anywhere under `fields`.
fn group_mut<'a>(fields: &'a mut [Field], id: &str) -> Option<&'a mut Field> {
    for f in fields {
        if f.kind == FieldKind::Group {
            if f.id == id {
                return Some(f);
            }
            if let Some(g) = group_mut(&mut f.children, id) {
                return Some(g);
            }
        }
    }
    None
}

fn schema_from_c(fields: &[RfPropertyField]) -> Result<PropertySchema, &'static str> {
    let mut schema = PropertySchema::new();
    for d in fields {
        let (f, category, parent) = field_from_c(d)?;
        if !parent.is_empty() {
            let group = schema.categories.iter_mut().find_map(|c| group_mut(&mut c.fields, &parent));
            group.ok_or("rfSetPropertySchema: a field's parent must be a GROUP field given before it")?.children.push(f);
            continue;
        }
        if schema.categories.last().is_none_or(|c| c.title != category) {
            let mut c = Category::new(&category, &category);
            c.collapsed = d.flags & RF_PROPERTY_FIELD_COLLAPSED_BIT != 0;
            schema.categories.push(c);
        }
        if let Some(c) = schema.categories.last_mut() {
            c.fields.push(f);
        }
    }
    Ok(schema)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetPropertySchema(context: RfContext, name: *const c_char, nameLength: usize, pFields: *const RfPropertyField, fieldCount: u32) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }).filter(|n| !n.is_empty()) else { return RF_ERROR_INVALID_ARGUMENT };
        let fields = if fieldCount == 0 || pFields.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(pFields, fieldCount as usize) } };
        match schema_from_c(fields) {
            Ok(schema) => {
                ui.set_schema(name, schema);
                crate::owner::track(c, || crate::owner::Reg::Schema(name.to_string()));
                RF_SUCCESS
            }
            Err(why) => fail(RF_ERROR_INVALID_ARGUMENT, why),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rfCreateContext, rfDestroyContext};

    /// A zeroed field with what every field needs.
    fn field(id: &'static str, label: &'static str, category: &'static str, kind: RfPropertyFieldKind) -> RfPropertyField {
        let mut f: RfPropertyField = unsafe { std::mem::zeroed() };
        f.sType = RF_STRUCTURE_TYPE_PROPERTY_FIELD;
        (f.id, f.idLength) = (id.as_ptr() as *const c_char, id.len());
        (f.label, f.labelLength) = (label.as_ptr() as *const c_char, label.len());
        (f.category, f.categoryLength) = (category.as_ptr() as *const c_char, category.len());
        f.kind = kind;
        f.precision = -1;
        f
    }

    #[test]
    fn a_schema_described_from_c() {
        let mut location = field("location", "Location", "Transform", RF_PROPERTY_FIELD_VEC3);
        (location.unit, location.unitLength) = (" m".as_ptr() as *const c_char, 2);
        location.precision = 2;
        location.defaultValue.r#type = RF_VALUE_TYPE_EDGES;
        location.defaultValue.number = [1.0, 2.0, 3.0, 0.0];
        let mut kind = field("kind", "Type", "Light", RF_PROPERTY_FIELD_ENUM);
        let options = "point=Point|spot=Spot|sun";
        (kind.options, kind.optionsLength) = (options.as_ptr() as *const c_char, options.len());
        kind.flags = RF_PROPERTY_FIELD_COLLAPSED_BIT;
        let mut blend = field("blend", "Blend", "Light", RF_PROPERTY_FIELD_NUMBER);
        (blend.minValue, blend.maxValue, blend.step) = (0.0, 1.0, 0.01);
        blend.flags = RF_PROPERTY_FIELD_SLIDER_BIT | RF_PROPERTY_FIELD_READ_ONLY_BIT;
        (blend.visibleWhen, blend.visibleWhenLength) = ("kind".as_ptr() as *const c_char, 4);
        blend.visibleValue.r#type = RF_VALUE_TYPE_STRING;
        (blend.visibleValue.string, blend.visibleValue.stringLength) = ("spot".as_ptr() as *const c_char, 4);
        let falloff = field("falloff", "Falloff", "Light", RF_PROPERTY_FIELD_GROUP);
        let mut start = field("falloff.start", "Start", "", RF_PROPERTY_FIELD_NUMBER);
        (start.parent, start.parentLength) = ("falloff".as_ptr() as *const c_char, 7);
        let fields = [location, kind, blend, falloff, start];

        unsafe {
            let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
            let mut ctx: RfContext = std::ptr::null_mut();
            assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
            assert_eq!(rfSetPropertySchema(ctx, "light".as_ptr() as *const c_char, 5, fields.as_ptr(), fields.len() as u32), RF_SUCCESS);
            let (_, ui) = owner_ui(ctx).unwrap();
            let schema = ui.schema("light").unwrap().0.clone();
            // the same schema the Rust builders make
            let want = PropertySchema::new()
                .category(Category::new("Transform", "Transform").field(Field::vec3("location", "Location").unit(" m").precision(2).default([1.0, 2.0, 3.0])))
                .category(
                    Category::new("Light", "Light")
                        .collapsed()
                        .field(Field::choice("kind", "Type", &[("point", "Point"), ("spot", "Spot"), ("sun", "sun")]))
                        .field(Field::number("blend", "Blend").range(0.0, 1.0).step(0.01).slider().read_only().visible_when("kind", "spot"))
                        .field(Field::group("falloff", "Falloff", vec![Field::number("falloff.start", "Start")])),
                );
            assert_eq!(*schema, want);

            // errors: a parent that is not there, a default of the wrong kind, no name
            let orphan = [start];
            assert_eq!(rfSetPropertySchema(ctx, "x".as_ptr() as *const c_char, 1, orphan.as_ptr(), 1), RF_ERROR_INVALID_ARGUMENT);
            let mut bad = field("on", "On", "A", RF_PROPERTY_FIELD_BOOL);
            bad.defaultValue.r#type = RF_VALUE_TYPE_STRING;
            assert_eq!(rfSetPropertySchema(ctx, "x".as_ptr() as *const c_char, 1, &bad, 1), RF_ERROR_INVALID_ARGUMENT);
            assert_eq!(rfSetPropertySchema(ctx, std::ptr::null(), 0, fields.as_ptr(), 1), RF_ERROR_INVALID_ARGUMENT);
            assert!(ui.schema("x").is_none());
            rfDestroyContext(ctx);
        }
    }
}
