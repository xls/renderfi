//! The glue between a [`Provider`] and `code-editor` widgets (rf-widgets):
//! completion lists, hover docs, color squares with the color picker,
//! numbers that a drag changes, and image previews. For an editor that
//! shows script code, the glue between the script host of the code and
//! the editor: the host answers ([`Assist::attach_script`]).

use crate::{Item, ItemKind, Language, Provider, Scanner, SpanKind, color};
use renderfi::{NodeId, ScriptItem, ScriptItemKind, ScriptTarget, Ui};
use rf_widgets::code::{self, CodeEvent, CompletionItem, CompletionKind, Completions, HoverPicture, Inline, InlineKind, LineDecorator, SignatureHelp};
use std::sync::Arc;

/// The text before a place that a request looks at, at most.
const WINDOW: usize = 64 * 1024;

/// The scanner of a provider as the editor's line decorator.
struct Decorator {
    scanner: Scanner,
    numbers: bool,
}

impl LineDecorator for Decorator {
    fn decorate(&self, line: &str, out: &mut Vec<Inline>) {
        for s in self.scanner.line(line) {
            match s.kind {
                SpanKind::Color(c) => out.push(Inline { start: s.start, end: s.end, kind: InlineKind::Color(c) }),
                SpanKind::Number if self.numbers => out.push(Inline { start: s.start, end: s.end, kind: InlineKind::Number }),
                SpanKind::Number => {}
            }
        }
    }

    fn recolor(&self, old: &str, argb: u32) -> String {
        color::recolor(old, argb)
    }
}

struct Editor {
    node: NodeId,
    language: Language,
    /// The items of the list shown last: what to do when one goes in.
    items: Vec<(ItemKind, bool)>,
    /// The catalog and the stylesheet names its decorator was made from.
    stamp: (usize, usize),
}

/// Code completion, hover docs, color squares and image previews for
/// `code-editor` widgets that hold RFML or CSS.
///
/// ```no_run
/// # use renderfi::{Ui, NodeId};
/// # fn demo(ui: &mut Ui, css_editor: NodeId) {
/// use rf_complete::{Assist, Language};
/// let mut assist = Assist::new();
/// assist.attach(ui, css_editor, Language::Css);
/// // with every action of the editor:
/// for event in rf_widgets::code::take_events(ui, css_editor) {
///     assist.handle(ui, css_editor, &event);
/// }
/// // after a stylesheet changed or a type was registered:
/// assist.refresh(ui);
/// # }
/// ```
pub struct Assist {
    provider: Provider,
    editors: Vec<Editor>,
    /// Editors that show script code, and the code (its host answers).
    scripts: Vec<(NodeId, ScriptTarget)>,
    /// Numbers can be changed with a sideways drag (on by default).
    numbers: bool,
}

impl Default for Assist {
    fn default() -> Assist {
        Assist::new()
    }
}

fn kind_of(kind: ItemKind) -> CompletionKind {
    match kind {
        ItemKind::Tag => CompletionKind::Class,
        ItemKind::Component => CompletionKind::Module,
        ItemKind::CloseTag | ItemKind::Keyword | ItemKind::PseudoClass => CompletionKind::Keyword,
        ItemKind::Attribute | ItemKind::Part => CompletionKind::Field,
        ItemKind::Event | ItemKind::Function | ItemKind::Action => CompletionKind::Function,
        ItemKind::Value | ItemKind::Unit => CompletionKind::Value,
        ItemKind::Property => CompletionKind::Property,
        ItemKind::Variable | ItemKind::Binding => CompletionKind::Variable,
        ItemKind::Color | ItemKind::Id => CompletionKind::Constant,
        ItemKind::Picker => CompletionKind::Snippet,
        ItemKind::Class => CompletionKind::Type,
        ItemKind::File => CompletionKind::File,
    }
}

fn code_item(i: Item) -> CompletionItem {
    CompletionItem { kind: kind_of(i.kind), detail: i.detail, insert: i.insert, doc: i.doc, caret_back: i.caret_back, color: i.color, ..CompletionItem::new(i.label, CompletionKind::Text) }
}

impl Assist {
    pub fn new() -> Assist {
        Assist { provider: Provider::new(), editors: Vec::new(), scripts: Vec::new(), numbers: true }
    }

    /// The provider: give it the markup a stylesheet is for
    /// ([`Provider::set_markup`]) and the app's action names.
    pub fn provider(&mut self) -> &mut Provider {
        &mut self.provider
    }

    /// Turn the drag on numbers on or off (for the editors attached after).
    pub fn set_number_drag(&mut self, on: bool) {
        self.numbers = on;
    }

    /// Serve `editor`, whose text is `language`: sets the characters that
    /// ask for a list and the line decorator (color squares, numbers).
    pub fn attach(&mut self, ui: &mut Ui, editor: NodeId, language: Language) {
        let (triggers, words) = match language {
            Language::Markup => ("< \"'/{:.", "-:./"),
            Language::Css => (": -.#@(,", "-./"),
        };
        let _ = ui.set(editor, "completion-triggers", triggers);
        let _ = ui.set(editor, "completion-word-chars", words);
        self.editors.retain(|e| e.node != editor);
        self.editors.push(Editor { node: editor, language, items: Vec::new(), stamp: (0, 0) });
        self.refresh(ui);
    }

    /// Serve `editor`, which shows script code: a script section or a
    /// script file of a host. The host of the code answers the requests
    /// (`ScriptHost::complete`, `hover`, `signature`). The diagnostics of
    /// the code stay the app's (the host's error marks).
    pub fn attach_script(&mut self, ui: &mut Ui, editor: NodeId, target: ScriptTarget) {
        // `.` and `::` ask for members; `(` and `,` ask for signature help by themselves
        let _ = ui.set(editor, "completion-triggers", ".:");
        self.editors.retain(|e| e.node != editor);
        self.scripts.retain(|(n, _)| *n != editor);
        self.scripts.push((editor, target));
    }

    /// The script code `editor` shows, when it is attached with
    /// [`Assist::attach_script`].
    pub fn script_of(&self, editor: NodeId) -> Option<&ScriptTarget> {
        self.scripts.iter().find(|(n, _)| *n == editor).map(|(_, t)| t)
    }

    /// Stop serving `editor`.
    pub fn detach(&mut self, ui: &mut Ui, editor: NodeId) {
        self.editors.retain(|e| e.node != editor);
        self.scripts.retain(|(n, _)| *n != editor);
        code::set_line_decorator(ui, editor, None);
    }

    /// Call after a stylesheet changed or a type was registered: the
    /// color squares of `var()` values and the known names follow. Costs
    /// two comparisons when nothing changed.
    pub fn refresh(&mut self, ui: &mut Ui) {
        let stamp = (Arc::as_ptr(&self.provider.catalog(ui)) as usize, Arc::as_ptr(&self.provider.sheet_names(ui)) as usize);
        for i in 0..self.editors.len() {
            if self.editors[i].stamp == stamp {
                continue;
            }
            self.editors[i].stamp = stamp;
            let scanner = self.provider.scanner(ui, self.editors[i].language);
            code::set_line_decorator(ui, self.editors[i].node, Some(Arc::new(Decorator { scanner, numbers: self.numbers })));
        }
    }

    /// The text a request about `offset` looks at, and where it starts:
    /// up to [`WINDOW`] bytes before the place (from a line start) and the
    /// rest of its line. A request costs the same in a small and in a huge file.
    fn window(ui: &mut Ui, editor: NodeId, offset: usize) -> Option<(String, usize)> {
        code::with_doc(ui, editor, |d| {
            let offset = offset.min(d.len());
            let from = d.line_start(d.pos(offset.saturating_sub(WINDOW)).line);
            let to = d.line_end(d.pos(offset).line);
            (d.slice(from, to), from)
        })
    }

    /// Show the completion list for the place `offset` of `editor` (None
    /// closes the list). `trigger`: the character that asked.
    pub fn complete(&mut self, ui: &mut Ui, editor: NodeId, offset: usize, trigger: Option<char>) -> bool {
        let Some(at) = self.editors.iter().position(|e| e.node == editor) else { return false };
        let Some((text, from)) = Assist::window(ui, editor, offset) else { return false };
        let mut list = self.provider.complete(ui, self.editors[at].language, &text, offset - from);
        // a space or a comma asks only where a value or an attribute goes
        if matches!(trigger, Some(' ' | ','))
            && let Some(l) = &list
            && !matches!(l.items[0].kind, ItemKind::Attribute | ItemKind::Event | ItemKind::Value | ItemKind::Color | ItemKind::Picker | ItemKind::Variable | ItemKind::Unit | ItemKind::Function)
        {
            list = None;
        }
        match list {
            Some(l) => {
                self.editors[at].items = l.items.iter().map(|i| (i.kind, i.again)).collect();
                let items = l.items.into_iter().map(code_item).collect();
                code::set_completions(ui, editor, Some(Completions { items, start: from + l.start, end: None }));
                true
            }
            None => {
                self.editors[at].items.clear();
                code::set_completions(ui, editor, None);
                false
            }
        }
    }

    /// Give every event of an attached editor (`code::take_events`). True:
    /// the event was a request that is now answered. The widgets must
    /// live in the UI (`Widgets::attach`) for "Pick a color" to open the
    /// picker; an app that keeps its `Widgets` calls [`Assist::handle_with`].
    pub fn handle(&mut self, ui: &mut Ui, editor: NodeId, event: &CodeEvent) -> bool {
        self.handle_inner(ui, None, editor, event)
    }

    /// Like [`Assist::handle`], for an app that keeps its `Widgets` itself.
    pub fn handle_with(&mut self, ui: &mut Ui, widgets: &mut rf_widgets::Widgets, editor: NodeId, event: &CodeEvent) -> bool {
        self.handle_inner(ui, Some(widgets), editor, event)
    }

    fn handle_inner(&mut self, ui: &mut Ui, widgets: Option<&mut rf_widgets::Widgets>, editor: NodeId, event: &CodeEvent) -> bool {
        if let Some(target) = self.script_of(editor).cloned() {
            return script_request(ui, editor, &target, event);
        }
        let Some(at) = self.editors.iter().position(|e| e.node == editor) else { return false };
        let language = self.editors[at].language;
        match *event {
            CodeEvent::Completion { offset, trigger } => {
                self.complete(ui, editor, offset, trigger);
                true
            }
            CodeEvent::CompletionAccepted { index } => {
                let Some(&(kind, again)) = self.editors[at].items.get(index) else { return false };
                let caret = code::selections(ui, editor).first().map_or(0, |s| s.1);
                if kind == ItemKind::Picker {
                    // the color that went in, in the picker
                    match widgets {
                        Some(w) => {
                            if code::begin_color_edit(ui, editor, caret) {
                                let _ = w.open_code_color(ui, editor);
                            }
                        }
                        None => {
                            code::pick_color(ui, editor, caret);
                        }
                    }
                } else if again {
                    // an attribute shows its values, a property too
                    self.complete(ui, editor, caret, None);
                }
                true
            }
            CodeEvent::Hover { offset } => {
                let Some((text, from)) = Assist::window(ui, editor, offset) else { return false };
                if let Some((a, b, preview)) = self.provider.image_at(ui, language, &text, offset - from) {
                    let range = (from + a, from + b);
                    match preview.error {
                        Some(_) => code::set_hover(ui, editor, range, &preview.caption()),
                        None => {
                            let picture = HoverPicture { src: preview.image.clone(), vector: preview.vector, width: preview.draw.0, height: preview.draw.1 };
                            code::set_hover_picture(ui, editor, range, &preview.caption(), picture);
                        }
                    }
                    return true;
                }
                match self.provider.hover(ui, language, &text, offset - from) {
                    Some(h) => {
                        code::set_hover(ui, editor, (from + h.start, from + h.end), &h.text);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }
}

fn script_kind(kind: ScriptItemKind) -> CompletionKind {
    match kind {
        ScriptItemKind::Text => CompletionKind::Text,
        ScriptItemKind::Keyword => CompletionKind::Keyword,
        ScriptItemKind::Function => CompletionKind::Function,
        ScriptItemKind::Method => CompletionKind::Method,
        ScriptItemKind::Field => CompletionKind::Field,
        ScriptItemKind::Property => CompletionKind::Property,
        ScriptItemKind::Variable => CompletionKind::Variable,
        ScriptItemKind::Type => CompletionKind::Class,
        ScriptItemKind::Interface => CompletionKind::Interface,
        ScriptItemKind::Enum => CompletionKind::Enum,
        ScriptItemKind::EnumMember | ScriptItemKind::Constant => CompletionKind::Constant,
        ScriptItemKind::Namespace => CompletionKind::Module,
        ScriptItemKind::Snippet => CompletionKind::Snippet,
    }
}

fn script_item(i: ScriptItem) -> CompletionItem {
    CompletionItem { kind: script_kind(i.kind), detail: i.detail, insert: (!i.insert.is_empty()).then_some(i.insert), doc: i.doc, caret_back: i.caret_back, ..CompletionItem::new(i.label, CompletionKind::Text) }
}

/// A request of an editor that shows script code: the host of the code
/// answers. True: it was a request (answered, or closed when the host had
/// nothing).
pub fn script_request(ui: &mut Ui, editor: NodeId, target: &ScriptTarget, event: &CodeEvent) -> bool {
    match *event {
        CodeEvent::Completion { offset, trigger } => {
            let text = code::text(ui, editor).unwrap_or_default();
            match ui.script_complete(target, &text, offset, trigger) {
                Some(list) if !list.items.is_empty() => {
                    let items = list.items.into_iter().map(script_item).collect();
                    code::set_completions(ui, editor, Some(Completions { items, start: list.start, end: None }));
                }
                _ => code::set_completions(ui, editor, None),
            }
            true
        }
        CodeEvent::Hover { offset } => {
            let text = code::text(ui, editor).unwrap_or_default();
            if let Some(h) = ui.script_hover(target, &text, offset) {
                code::set_hover(ui, editor, (h.start, h.end), &h.text);
            }
            true
        }
        CodeEvent::Signature { offset, trigger } => {
            let text = code::text(ui, editor).unwrap_or_default();
            let help = ui.script_signature(target, &text, offset, trigger).map(|s| SignatureHelp { label: s.label, params: s.params, active: s.active, doc: s.doc });
            code::set_signature(ui, editor, help);
            true
        }
        _ => false,
    }
}
