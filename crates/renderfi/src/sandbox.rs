//! Documents that are not trusted: markup from a server, from a user, from
//! a plugin. The app loads such a document into a container node with a
//! [`DocumentPolicy`], and the document then lives in a sandbox:
//!
//! - **Contained.** It paints and takes the pointer only inside the box of
//!   its container, whatever its styles say. Popups of widgets stay inside
//!   too, unless the policy allows them out. An optional badge marks it.
//! - **Elements.** Built-in elements only, plus the ones the policy lists.
//!   No `<component>` definitions, no `modal`.
//! - **Files.** With an [`OriginPolicy`], includes, stylesheets and images
//!   come only from the allowed origins and schemes, never from local
//!   files, and never from this computer or the local network.
//! - **Actions.** Only the listed action names reach the app, with their
//!   payload kind checked. The others are dropped and logged
//!   ([`Ui::take_blocked_actions`], and a warning).
//! - **Limits.** Nodes, depth, includes, CSS bytes, selector length, image
//!   pixels and decoded bytes are limited while parsing and decoding.
//! - **Style.** Its CSS styles only its own nodes (the scope scheme of
//!   components: the container is the host). The app's CSS reaches in only
//!   when the policy says so.
//! - **Data.** Bindings (`{path}`) only to the listed data paths.
//!
//! Markup loaded the usual way (`load_markup`, `load_markup_file`) is the
//! app's own and trusted: nothing here runs for it. Every hook starts with
//! a check that is false while no document is loaded.
//!
//! See docs/security.md for the threat model.

use crate::assets::{FetchCheck, is_url, normalize_path};
use crate::input::Action;
use crate::{NodeId, Ui, Value};
use rf_markup::{AttrMatch, Stylesheet};
use std::collections::HashMap;
use std::sync::Arc;

/// Style scopes of documents start here, above every type id (the scopes
/// of components).
pub(crate) const DOC_SCOPE_BASE: u32 = 0x8000_0000;

/// URL schemes of the bundles of documents start so (`rfdoc<number>`).
/// The number is random: a document cannot guess the scheme of another
/// document's bundle. And a guess would not help: see `allows`.
pub(crate) const BUNDLE_SCHEME: &str = "rfdoc";

/// What a document that is not trusted may do. `DocumentPolicy::default()`
/// allows the least; widen it field by field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocumentPolicy {
    /// Element names allowed besides the built-in ones (`box`, `text`,
    /// `image`, `svg`, `input`...): native widgets and components of the
    /// app. Each one runs app code with attributes the document chooses.
    pub elements: Vec<String>,
    /// Popups of widgets in the document (menus, lists) may leave the
    /// container. False: they are made inside it and are cut at its edge.
    pub popups: bool,
    /// A frame around the container with this label (for example "Remote
    /// content"), drawn over the document: it cannot hide or copy it away.
    pub badge: Option<String>,
    /// Where files may come from. None: the rules of all markup (a remote
    /// file loads only from its own origin). Set it for remote documents.
    pub origins: Option<OriginPolicy>,
    /// The actions that reach the app. All others are dropped and logged.
    pub actions: Vec<ActionRule>,
    /// Data paths the document may bind to (`{user.name}`, `<repeat
    /// each={items}>`): a path, or a prefix of it up to a dot. Empty: none.
    pub data: Vec<String>,
    /// Signal paths the document may write, with `{bind path}` and with
    /// handlers (`on-click={open = !open}`): a path, or a prefix of it up
    /// to a dot. Empty, the default: the document writes nothing.
    pub write: Vec<String>,
    pub limits: DocumentLimits,
    /// The app's stylesheets also style the document. False: only its own
    /// CSS and what it inherits from the container (fonts, colors, variables).
    pub app_styles: bool,
    /// `[attr=value]` selectors work. They let CSS react to values (typed
    /// text, app state on bound nodes) and, with images from a URL, send
    /// them out. False: rules with such a selector are dropped.
    pub attribute_selectors: bool,
    /// A bundle must be signed with the secret key of this public key.
    pub signer: Option<[u8; 32]>,
    /// For script hosts (docs/scripting.md): what a script of this
    /// document may use. renderfi only stores the list.
    pub capabilities: Vec<String>,
    /// The MIME types of script sections that may run in the document
    /// (`text/angelscript`). Empty, the default: a `<script>` in the
    /// document is an error and nothing runs. A listed type still needs a
    /// registered host, and that host must keep the script to what
    /// `capabilities` allows: renderfi cannot limit what script code does.
    pub scripts: Vec<String>,
}

impl DocumentPolicy {
    /// The strict policy (the same as `default()`).
    pub fn untrusted() -> DocumentPolicy {
        DocumentPolicy::default()
    }

    /// Allow an element type besides the built-in ones.
    pub fn allow_element(mut self, name: &str) -> Self {
        self.elements.push(name.to_string());
        self
    }

    /// Let the action `name` reach the app when its payload is of `payload`
    /// kind. A name that ends in `*` allows every name that starts so.
    pub fn allow_action(mut self, name: &str, payload: PayloadKind) -> Self {
        self.actions.push(ActionRule { name: name.to_string(), payload });
        self
    }

    /// Let the document bind to a data path (and the paths below it).
    pub fn allow_data(mut self, path: &str) -> Self {
        self.data.push(path.to_string());
        self
    }

    /// Let the document write a signal path (and the paths below it),
    /// with `{bind path}` and with handlers like `on-click={path = value}`.
    pub fn allow_write(mut self, path: &str) -> Self {
        self.write.push(path.to_string());
        self
    }

    pub fn origins(mut self, origins: OriginPolicy) -> Self {
        self.origins = Some(origins);
        self
    }

    pub fn badge(mut self, label: &str) -> Self {
        self.badge = Some(label.to_string());
        self
    }

    pub fn limits(mut self, limits: DocumentLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Only bundles signed with the secret key of `public_key` load.
    pub fn signed_by(mut self, public_key: [u8; 32]) -> Self {
        self.signer = Some(public_key);
        self
    }

    pub fn capability(mut self, name: &str) -> Self {
        self.capabilities.push(name.to_string());
        self
    }

    /// Let script sections of this MIME type run in the document (see
    /// `scripts`).
    pub fn allow_script(mut self, mime: &str) -> Self {
        self.scripts.push(mime.trim().to_ascii_lowercase());
        self
    }
}

/// Where the files of a document may come from (like CORS in browsers,
/// but the app decides, not the server). The document's own origin is
/// always allowed.
#[derive(Clone, Debug, PartialEq)]
pub struct OriginPolicy {
    /// URL schemes that load. Default: `https` only.
    pub schemes: Vec<String>,
    /// Other origins that load, like `https://cdn.example.com` (scheme,
    /// host and, when not the default, port).
    pub origins: Vec<String>,
    /// `<include>` may load markup from those other origins too. False:
    /// markup comes from the document's own origin only.
    pub cross_origin_includes: bool,
    /// Hosts on this computer or the local network load (`localhost`,
    /// `192.168.x.x`, `10.x.x.x`, `.local` names...). False: they are
    /// refused, also when a public name or a redirect leads there.
    pub private_hosts: bool,
}

impl Default for OriginPolicy {
    fn default() -> Self {
        OriginPolicy { schemes: vec!["https".into()], origins: Vec::new(), cross_origin_includes: false, private_hosts: false }
    }
}

impl OriginPolicy {
    /// The document's own origin only, over https, no private hosts.
    pub fn same_origin() -> OriginPolicy {
        OriginPolicy::default()
    }

    pub fn allow_origin(mut self, origin: &str) -> Self {
        self.origins.push(origin.trim_end_matches('/').to_string());
        self
    }

    pub fn allow_scheme(mut self, scheme: &str) -> Self {
        self.schemes.push(scheme.to_ascii_lowercase());
        self
    }

    pub fn allow_private_hosts(mut self) -> Self {
        self.private_hosts = true;
        self
    }

    pub fn allow_cross_origin_includes(mut self) -> Self {
        self.cross_origin_includes = true;
        self
    }
}

/// One action a document may send to the app.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionRule {
    /// The action name (`on-click="buy"` sends `buy`). A `*` at the end
    /// allows every name with that start.
    pub name: String,
    pub payload: PayloadKind,
}

/// What the payload of an allowed action may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayloadKind {
    /// No payload (clicks, presses, changes).
    None,
    /// Text of at most this many bytes, or no payload.
    Text(usize),
    /// A number or a truth value, or no payload.
    Number,
    /// Anything.
    Any,
}

impl PayloadKind {
    fn fits(self, v: &Value) -> bool {
        match (self, v) {
            (PayloadKind::Any, _) | (_, Value::Null) => true,
            (PayloadKind::Text(max), Value::String(s)) => s.len() <= max,
            (PayloadKind::Number, Value::Int(_) | Value::Float(_) | Value::Bool(_)) => true,
            _ => false,
        }
    }
}

/// The most a document may use. Checked while parsing and decoding: the
/// work stops at the limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentLimits {
    /// Bytes of one markup file.
    pub markup_bytes: usize,
    /// Nodes of the document, includes counted.
    pub nodes: usize,
    /// Nesting of elements below the container.
    pub depth: usize,
    /// How many files `<include>` may load in all.
    pub includes: usize,
    /// How deep includes may nest (a file that includes a file...).
    pub include_depth: usize,
    /// Bytes of CSS: the `<style>` elements of one file, and all linked and
    /// imported files together.
    pub stylesheet_bytes: usize,
    /// Parts of one selector (`a b > c` has three). Rules with longer
    /// selectors are dropped.
    pub selector_parts: usize,
    /// Pixels of one image (width times height; for animations the canvas).
    pub image_pixels: u64,
    /// Bytes of decoded images of the document together (4 per pixel).
    pub decoded_bytes: u64,
    /// Fonts the document may load. Documents cannot load fonts yet
    /// (there is no `@font-face`); the limit is here for when they can.
    pub fonts: usize,
}

impl Default for DocumentLimits {
    fn default() -> Self {
        DocumentLimits {
            markup_bytes: 1 << 20,
            nodes: 10_000,
            depth: 64,
            includes: 16,
            include_depth: 4,
            stylesheet_bytes: 256 << 10,
            selector_parts: 8,
            image_pixels: 16 << 20,
            decoded_bytes: 256 << 20,
            fonts: 0,
        }
    }
}

/// What to load as a document (see [`Ui::load_document`]).
#[derive(Clone, Debug)]
pub enum DocumentSource<'a> {
    /// Markup text. `base` is the URL (or asset path) it came from:
    /// relative paths in it are resolved against it, and it is the
    /// document's origin. Without a base the document can load no files.
    Markup { text: &'a str, base: Option<&'a str> },
    /// An asset path or a URL (needs `Ui::set_url_source`). A URL is
    /// fetched without blocking; the content appears when it arrives.
    File(&'a str),
    /// A `.rfb` bundle (see rf-bundle) and the markup file in it to show.
    /// The document reads its files from the bundle only. With
    /// `DocumentPolicy::signer` the bundle must carry a good signature.
    Bundle { bytes: &'a [u8], entry: &'a str },
}

/// An action that a document sent and its policy did not let through.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockedAction {
    /// The container of the document.
    pub document: NodeId,
    /// The node that has the handler.
    pub node: NodeId,
    pub name: String,
    pub event: &'static str,
    /// "not in the policy's action list" or "the payload is not ...".
    pub reason: String,
}

/// What kind of file a reference loads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefKind {
    Include,
    Style,
    Image,
}

/// One loaded document.
pub(crate) struct Doc {
    pub policy: Arc<DocumentPolicy>,
    pub scope: u32,
    /// The address of the document and its bundle.
    pub place: Place,
    nodes: usize,
    includes: usize,
    pub sheet_bytes: usize,
    decoded_bytes: u64,
    /// Image names counted in `decoded_bytes`.
    counted: Vec<String>,
    /// Stylesheet slots of the document.
    slots: Vec<String>,
    /// SVG pictures written inside the document's markup, by the name
    /// they are kept under (removed with the document).
    svgs: Vec<String>,
}

/// The document being built: every node made now belongs to it.
#[derive(Clone, Copy)]
pub(crate) struct Building {
    pub doc: NodeId,
    /// Depth of the file being built, below the container.
    depth: usize,
    /// Count the nodes against the document's limit.
    count: bool,
}

#[derive(Default)]
pub(crate) struct Sandbox {
    docs: HashMap<NodeId, Doc>,
    next_scope: u32,
    pub building: Option<Building>,
    blocked: Vec<BlockedAction>,
    /// How deep in the tree the markup node being built is. For all
    /// markup: the hard nesting limit counts includes and rows too.
    pub depth: usize,
    /// Nodes outside a container that belong to its document all the same
    /// (node -> container): popups that the policy lets out of the
    /// container. The policy holds for them and for the nodes below them.
    adopted: HashMap<NodeId, NodeId>,
}

impl Sandbox {
    #[inline]
    pub fn active(&self) -> bool {
        cfg!(feature = "sandbox") && !self.docs.is_empty()
    }

    pub fn doc(&self, container: NodeId) -> Option<&Doc> {
        if !cfg!(feature = "sandbox") {
            return None;
        }
        self.docs.get(&container)
    }

    /// Rows of a repeat are built now: they belong to the template's
    /// document (not counted again: the app's data decides how many rows
    /// there are). Returns the state to put back after.
    pub fn enter_rows(&mut self, doc: Option<NodeId>) -> Option<Building> {
        let outer = self.building;
        if self.building.is_none()
            && let Some(doc) = doc.filter(|d| self.docs.contains_key(d))
        {
            self.building = Some(Building { doc, depth: 0, count: false });
        }
        outer
    }
}

/// `scheme://host:port` of a URL of any scheme, lower case (None: no such part).
pub(crate) fn origin_of(url: &str) -> Option<String> {
    if let Some(o) = rf_http::origin(url) {
        return Some(o.to_ascii_lowercase());
    }
    let (scheme, rest) = url.split_once("://")?;
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        return None; // a broken http URL has no origin
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    Some(format!("{}://{}", scheme.to_ascii_lowercase(), authority.to_ascii_lowercase()))
}

fn same_origin(a: &str, b: &str) -> bool {
    matches!((origin_of(a), origin_of(b)), (Some(x), Some(y)) if x == y)
}

/// Where a document is, for the file rules: its address and its bundle.
#[derive(Clone, Default)]
pub(crate) struct Place {
    /// The URL or asset path of the document (None: text without one).
    pub base: Option<String>,
    /// The URL scheme of the document's own bundle (`rfdoc...`), if it has one.
    pub bundle: Option<String>,
}

/// The folder rule of a local document: `target` (an asset path) must be
/// below the folder of `base`.
fn in_folder_of(base: &str, target: &str) -> Result<(), String> {
    let dir = base.rsplit_once('/').map_or("", |(d, _)| d);
    if dir.is_empty() || target.strip_prefix(dir).is_some_and(|r| r.starts_with('/')) { Ok(()) } else { Err(format!("'{target}' is outside the folder of the document ({dir}/)")) }
}

/// May a document with this policy at `place` load `target` (a resolved
/// URL or asset path)? Every load of a document asks here: includes,
/// stylesheets, imports, images and SVG files, and each redirect of them.
pub(crate) fn allows(policy: &DocumentPolicy, place: &Place, target: &str, kind: RefKind) -> Result<(), String> {
    let base = place.base.as_deref();
    let remote_base = base.filter(|b| is_url(b));
    let scheme = if is_url(target) { target.split_once("://").map_or("", |(s, _)| s).to_ascii_lowercase() } else { String::new() };
    if scheme.starts_with(BUNDLE_SCHEME) {
        // the files of a bundle are for the document that came from it
        let own = place.bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&scheme)) && remote_base.is_some_and(|b| same_origin(b, target));
        return if own { Ok(()) } else { Err(format!("'{target}': not the bundle of this document")) };
    }
    let Some(base) = base else {
        return Err(format!("'{target}': this document has no address, so it can load no files"));
    };
    let Some(op) = &policy.origins else {
        // no origin policy: a document stays where it came from. A remote
        // one on its origin, a local one in its folder (and off the network).
        return match remote_base {
            Some(b) if same_origin(b, target) => Ok(()),
            Some(b) => Err(format!("'{target}': a file from {} may only load files from the same origin", origin_of(b).unwrap_or_default())),
            None if is_url(target) => Err(format!("'{target}': a local document loads from the network only with an origin policy (DocumentPolicy::origins)")),
            None => in_folder_of(base, target),
        };
    };
    if !is_url(target) {
        // a local path: only for a local document, and only below its folder
        if remote_base.is_some() {
            return Err(format!("'{target}': a remote document cannot load local files"));
        }
        return in_folder_of(base, target);
    }
    let own = remote_base.is_some_and(|b| same_origin(b, target));
    if !op.schemes.contains(&scheme) {
        return Err(format!("'{target}': the scheme '{scheme}' is not allowed (allowed: {})", op.schemes.join(", ")));
    }
    let listed = || origin_of(target).is_some_and(|o| op.origins.iter().any(|a| origin_of(&format!("{a}/")).is_some_and(|a| a == o)));
    if !own && (kind == RefKind::Include && !op.cross_origin_includes) {
        return Err(format!("'{target}': markup is included from the document's own origin only"));
    }
    if !own && !listed() {
        return Err(format!("'{target}': the origin {} is not allowed", origin_of(target).unwrap_or_default()));
    }
    if !op.private_hosts
        && let Ok(u) = rf_http::parse_url(target)
        && rf_http::is_private_host(u.host)
    {
        return Err(format!("'{target}': {} is on this computer or the local network", u.host));
    }
    Ok(())
}

/// The check a fetch for a document carries to the source: every URL (the
/// redirects too) must pass the policy, and no address may be private
/// unless the policy allows it.
pub(crate) fn fetch_check(policy: &Arc<DocumentPolicy>, place: &Place, kind: RefKind) -> FetchCheck {
    let (policy, place) = (policy.clone(), place.clone());
    Arc::new(move |hop| match hop {
        rf_http::Hop::Url(u) => allows(&policy, &place, u, kind),
        rf_http::Hop::Addr(ip) => match &policy.origins {
            Some(op) if !op.private_hosts && rf_http::is_private_address(ip) => Err(format!("{ip} is on this computer or the local network")),
            _ => Ok(()),
        },
    })
}

/// The check for a file that markup from URL `referrer` loads, without a
/// document policy: redirects stay on the referrer's origin.
pub(crate) fn same_origin_check(referrer: &str) -> FetchCheck {
    let referrer = referrer.to_string();
    Arc::new(move |hop| match hop {
        rf_http::Hop::Url(u) if !same_origin(&referrer, u) => Err(format!("'{u}': a file from {} may only load files from the same origin", origin_of(&referrer).unwrap_or_default())),
        _ => Ok(()),
    })
}

/// Take out of a document's stylesheet what the policy does not allow.
/// Returns what was dropped, for warnings.
pub(crate) fn sanitize_sheet(policy: &DocumentPolicy, sheet: &mut Stylesheet) -> Vec<String> {
    let mut dropped = Vec::new();
    let before = sheet.rules.len();
    sheet.rules.retain(|rule| {
        for sel in &rule.selectors {
            // every part counts, also the ones inside :not(), :is(),
            // :where(), :has() and :nth-child(... of S)
            let (mut parts, mut host, mut value) = (0usize, false, false);
            sel.visit(&mut |c| {
                parts += 1;
                host |= c.host || c.part.is_some();
                // every form that reads a value: [a=b], [a^=b], [a$=b],
                // [a*=b], [a~=b], [a|=b], with or without the `i` flag
                value |= c.attrs.iter().any(|a| !matches!(a, AttrMatch::Exists(_)));
            });
            let why = if parts > policy.limits.selector_parts {
                Some(format!("it has more than {} parts", policy.limits.selector_parts))
            } else if host {
                Some(":host and ::part() are for components".to_string())
            } else if !policy.attribute_selectors && value {
                Some("selectors that test the value of an attribute are off for this document".to_string())
            } else {
                None
            };
            if let Some(why) = why {
                dropped.push(format!("{}: the rule '{sel}' is dropped: {why}", rule.pos));
                return false;
            }
        }
        true
    });
    if sheet.rules.len() != before {
        // the byte spans of the rules (for tools) no longer line up
        sheet.spans = None;
    }
    // `@property` and `@font-face` are for the whole app: a document
    // cannot change how the app's custom properties work or add fonts
    if !sheet.properties.is_empty() {
        dropped.push(format!("{} @property rules are dropped: a document cannot register properties", sheet.properties.len()));
        sheet.properties.clear();
    }
    if !sheet.font_faces.is_empty() {
        dropped.push(format!("{} @font-face rules are dropped: a document cannot load fonts", sheet.font_faces.len()));
        sheet.font_faces.clear();
    }
    dropped
}

fn element_children(ui: &Ui, node: NodeId) -> Vec<NodeId> {
    ui.ctx.node(node).map(|n| n.children.clone()).unwrap_or_default()
}

impl Ui {
    // ---- loading ---------------------------------------------------------------

    /// Load a document that is not trusted into `container` (a node of the
    /// app, usually a `box` with a size). What was in the container before
    /// is destroyed. The policy holds for everything the document does
    /// from now on: files it loads later, actions it sends, rows of its
    /// repeats.
    ///
    /// Err: the container is no node, the markup has errors or passes a
    /// limit, the bundle is broken or not signed as the policy asks. A URL
    /// that fails later is reported like any asset (`asset_events`,
    /// warnings). On Err the container is left empty.
    pub fn load_document(&mut self, container: NodeId, source: DocumentSource, policy: &DocumentPolicy) -> Result<(), String> {
        if !cfg!(feature = "sandbox") {
            return Err("load_document: needs the renderfi feature 'sandbox', which this build leaves out".into());
        }
        if self.ctx.node(container).is_none() {
            return Err("load_document: the container is not a node".into());
        }
        self.unload_document(container);
        for c in element_children(self, container) {
            let _ = self.ctx.destroy(c);
        }
        self.sandbox.next_scope += 1;
        let scope = DOC_SCOPE_BASE | (self.sandbox.next_scope & 0x7fff_ffff);
        let mut doc = Doc { policy: Arc::new(policy.clone()), scope, place: Place::default(), nodes: 0, includes: 0, sheet_bytes: 0, decoded_bytes: 0, counted: Vec::new(), slots: Vec::new(), svgs: Vec::new() };
        let mut bundle_text = None;
        let mut text_now: Option<&str> = None;
        match &source {
            DocumentSource::Markup { text, base } => {
                doc.place.base = base.map(|b| b.trim().to_string());
                text_now = Some(text);
            }
            DocumentSource::File(path) => {
                let path = path.trim();
                doc.place.base = Some(if is_url(path) { path.to_string() } else { normalize_path(path).ok_or_else(|| format!("'{path}' is not a path inside the assets"))? });
            }
            DocumentSource::Bundle { bytes, entry } => {
                let bundle = match &policy.signer {
                    Some(key) => crate::BundleAssets::from_signed_rfb(bytes.to_vec(), key),
                    None => crate::BundleAssets::from_rfb(bytes.to_vec()),
                }
                .map_err(|e| format!("load_document: {e}"))?;
                let entry = normalize_path(entry).ok_or_else(|| format!("'{entry}' is not a path inside the bundle"))?;
                let text = bundle.get(&entry).ok_or_else(|| format!("{entry}: not found in the bundle"))?;
                bundle_text = Some(String::from_utf8_lossy(&text).into_owned());
                let scheme = self.new_bundle_scheme();
                doc.place.base = Some(format!("{scheme}://b/{entry}"));
                self.assets.doc_bundles.insert(scheme.clone(), Arc::new(bundle));
                doc.place.bundle = Some(scheme);
            }
        }
        if let (Some(_), None) = (&policy.signer, &doc.place.bundle) {
            return Err("load_document: the policy asks for a signed bundle; markup text and files carry no signature".into());
        }
        let base = doc.place.base.clone();
        // the document's own address must pass its policy too
        if let Some(b) = base.as_deref().filter(|b| is_url(b))
            && let Err(e) = allows(policy, &doc.place, b, RefKind::Include)
        {
            self.drop_bundle(&doc);
            return Err(format!("load_document: {e}"));
        }
        self.ctx.set_document_scope(container, Some((scope, policy.app_styles)));
        let badge = policy.badge.as_deref().filter(|b| !b.is_empty()).and_then(|b| Some(self.frame.badge(&self.fonts, self.font_set?, b)));
        self.frame.set_contained(container, true, badge);
        self.sandbox.docs.insert(container, doc);
        let built = match (text_now.or(bundle_text.as_deref()), base) {
            (Some(text), base) => self.build_document_file(container, text, base.as_deref()),
            (None, Some(path)) if self.assets.is_sync(&path) => match self.read_asset(&path) {
                Some(bytes) => self.build_document_file(container, &String::from_utf8_lossy(&bytes), Some(&path)),
                None => Err(format!("{path}: not found in the assets")),
            },
            (None, Some(url)) => self.start_remote_document(container, &url),
            (None, None) => Err("no markup".into()),
        };
        if built.is_err() {
            self.unload_document(container);
        }
        built
    }

    /// Take the document out of `container`: its nodes are destroyed, its
    /// stylesheets removed, and the container is a plain node again.
    /// Nothing happens when the container holds no document.
    pub fn unload_document(&mut self, container: NodeId) {
        if !self.sandbox.docs.contains_key(&container) {
            return;
        }
        // actions that wait for `take_actions`: the policy decides now,
        // while the nodes that sent them are still known as the document's
        let mut waiting = std::mem::take(&mut self.input.pending);
        self.filter_actions(&mut waiting);
        self.input.pending = waiting;
        let Some(doc) = self.sandbox.docs.remove(&container) else { return };
        for c in element_children(self, container) {
            let _ = self.ctx.destroy(c);
        }
        self.forget_document(container, doc);
    }

    /// Clean up after a document whose nodes are gone.
    fn forget_document(&mut self, container: NodeId, doc: Doc) {
        for slot in &doc.slots {
            self.remove_stylesheet(slot);
        }
        self.unload_document_scripts(container); // script.rs
        self.assets.forget_failed_of(container);
        for name in &doc.svgs {
            self.vectors.remove(name);
        }
        // popups of the document outside the container go with it
        let out: Vec<NodeId> = self.sandbox.adopted.iter().filter(|(_, c)| **c == container).map(|(n, _)| *n).collect();
        for n in out {
            self.sandbox.adopted.remove(&n);
            let _ = self.ctx.destroy(n);
        }
        self.drop_bundle(&doc);
        if self.ctx.node(container).is_some() {
            self.ctx.set_document_scope(container, None);
        }
        self.frame.set_contained(container, false, None);
    }

    /// A new URL scheme for the bundle of a document: `rfdoc` and a number
    /// that no document can guess and no live bundle has.
    fn new_bundle_scheme(&mut self) -> String {
        use std::hash::{BuildHasher, Hasher};
        loop {
            // (the hash keys of the standard library are random per process)
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u32(self.sandbox.next_scope);
            let scheme = format!("{BUNDLE_SCHEME}{:016x}", h.finish());
            if !self.assets.doc_bundles.contains_key(&scheme) {
                return scheme;
            }
        }
    }

    fn drop_bundle(&mut self, doc: &Doc) {
        if let Some(scheme) = &doc.place.bundle {
            self.assets.doc_bundles.remove(scheme);
        }
    }

    /// At the start of `update`: forget documents whose container was destroyed.
    pub(crate) fn sandbox_before_update(&mut self) {
        if !self.sandbox.adopted.is_empty() {
            let ctx = &self.ctx;
            self.sandbox.adopted.retain(|n, _| ctx.node(*n).is_some());
        }
        let gone: Vec<NodeId> = self.sandbox.docs.keys().copied().filter(|&c| self.ctx.node(c).is_none()).collect();
        for c in gone {
            if let Some(doc) = self.sandbox.docs.remove(&c) {
                self.forget_document(c, doc);
            }
        }
    }

    /// A document from a URL: an include node in the container gets the
    /// content when it arrives (assets/refs.rs builds it under the policy).
    fn start_remote_document(&mut self, container: NodeId, url: &str) -> Result<(), String> {
        let node = self.ctx.create(crate::atoms::INCLUDE).map_err(|e| e.to_string())?;
        let _ = self.ctx.set_host(node, container);
        let _ = self.ctx.set(node, crate::atoms::SRC, url);
        // the document fills its container
        let _ = self.set_style(node, "width: 100%; height: 100%");
        let _ = self.ctx.append_child(container, node);
        self.assets.new_includes.push(node);
        self.finish_includes(node, Vec::new());
        Ok(())
    }

    // ---- lookups -----------------------------------------------------------------

    /// The container of the document that `node` is in (the nearest one
    /// above it), or None for the app's own nodes.
    pub fn document_of(&self, node: NodeId) -> Option<NodeId> {
        if !self.sandbox.active() {
            return None;
        }
        let adopted = !self.sandbox.adopted.is_empty();
        let mut child = node;
        let mut cur = self.ctx.node(node)?.parent;
        loop {
            if adopted
                && let Some(&c) = self.sandbox.adopted.get(&child)
                && self.sandbox.docs.contains_key(&c)
            {
                return Some(c);
            }
            let p = cur?;
            if self.sandbox.docs.contains_key(&p) {
                return Some(p);
            }
            child = p;
            cur = self.ctx.node(p)?.parent;
        }
    }

    /// Make `node` (and what is below it) part of the document that
    /// `owner` is in, though it is outside the document's container. For
    /// widget code that makes a popup of a document's widget at the root
    /// (`DocumentPolicy::popups`): the action allowlist and the file rules
    /// of the document then hold for the popup too, and the popup goes
    /// away with the document. Nothing happens when `owner` is in no
    /// document.
    pub fn adopt_into_document(&mut self, node: NodeId, owner: NodeId) {
        if let Some(c) = self.document_of(owner)
            && self.ctx.node(node).is_some()
            && self.document_of(node) != Some(c)
        {
            self.sandbox.adopted.insert(node, c);
        }
    }

    /// The policy of the document in `container`.
    pub fn document_policy(&self, container: NodeId) -> Option<&DocumentPolicy> {
        self.sandbox.docs.get(&container).map(|d| &*d.policy)
    }

    /// For script hosts: the capabilities a script on `node` may use
    /// (`DocumentPolicy::capabilities` of its document). None: the node is
    /// the app's own, not in a document.
    pub fn document_capabilities(&self, node: NodeId) -> Option<&[String]> {
        let c = self.document_of(node)?;
        self.sandbox.docs.get(&c).map(|d| d.policy.capabilities.as_slice())
    }

    /// For script hosts and network code (rf-net): the check that a
    /// request made for `node` must pass, from the `OriginPolicy` of the
    /// sandboxed document it is in. It sees every URL (the redirects too)
    /// and every address. None: the node is the app's own.
    pub fn network_check(&self, node: NodeId) -> Option<FetchCheck> {
        let c = self.document_of(node)?;
        self.document_fetch_check(c, RefKind::Image)
    }

    /// The node with this `id` inside the document of `container`.
    /// (`Ui::find` never returns a node of a document.)
    pub fn find_in_document(&self, container: NodeId, id: &str) -> Option<NodeId> {
        self.sandbox.docs.get(&container)?;
        let mut stack = element_children(self, container);
        stack.reverse();
        while let Some(n) = stack.pop() {
            let node = self.ctx.node(n)?;
            if node.get_set(crate::atoms::ID).and_then(Value::as_str) == Some(id) {
                return Some(n);
            }
            stack.extend(node.children.iter().rev());
        }
        None
    }

    /// The app's own nodes in tree order: the insides of documents are
    /// left out (`find`, `find_by_class`).
    pub(crate) fn own_nodes(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.ctx.root().into_iter().collect();
        while let Some(n) = stack.pop() {
            out.push(n);
            if self.sandbox.docs.contains_key(&n) {
                continue;
            }
            if let Some(node) = self.ctx.node(n) {
                stack.extend(node.children.iter().rev());
            }
        }
        out
    }

    /// Where a popup of `owner` goes when it may not leave its document:
    /// the document's container. None: the usual place.
    pub fn document_popup_scope(&self, owner: NodeId) -> Option<NodeId> {
        let c = self.document_of(owner)?;
        (!self.sandbox.docs.get(&c)?.policy.popups).then_some(c)
    }

    // ---- actions -------------------------------------------------------------------

    /// Actions that documents sent and their policies did not let through,
    /// since the last call (the latest 256). Tools show them; an app can
    /// log them. Each one is also a warning (`take_warnings`).
    pub fn take_blocked_actions(&mut self) -> Vec<BlockedAction> {
        std::mem::take(&mut self.sandbox.blocked)
    }

    /// The same list, left in place (for tools that only look).
    pub fn blocked_actions(&self) -> &[BlockedAction] {
        &self.sandbox.blocked
    }

    /// Drop the actions of documents that their policy does not list.
    pub(crate) fn filter_actions(&mut self, actions: &mut Vec<Action>) {
        // handlers of markup that write a signal (signals.rs): they run
        // here, and no action goes to the app
        self.run_signal_handlers(actions);
        if !self.sandbox.active() || actions.is_empty() {
            return;
        }
        if !self.scripts.is_empty() {
            // a document with scripts: they get its actions first, and what
            // they do not take is filtered then (script.rs)
            actions.retain(|a| match self.document_of(a.node) {
                Some(c) => !self.hold_script_action(a, c),
                None => true,
            });
        }
        self.filter_actions_now(actions);
    }

    /// `filter_actions` without the scripts' turn.
    pub(crate) fn filter_actions_now(&mut self, actions: &mut Vec<Action>) {
        if !self.sandbox.active() || actions.is_empty() {
            return;
        }
        let mut blocked = Vec::new();
        actions.retain(|a| {
            let Some(c) = self.document_of(a.node) else { return true };
            let Some(reason) = self.action_refusal(c, a) else { return true };
            blocked.push(BlockedAction { document: c, node: a.node, name: a.name.to_string(), event: a.event, reason });
            false
        });
        for b in blocked {
            self.action_blocked(b);
        }
    }

    /// Drop from `actions` the ones that nodes of sandboxed documents sent
    /// and their policies do not list (they go to
    /// [`Ui::take_blocked_actions`]). `Ui::input`, `Ui::take_actions` and
    /// the other functions of the UI that return actions do this already.
    /// It is for code that makes actions from the handler properties of
    /// nodes itself (a widget library: `on-change` of a checkbox) and
    /// hands them to the app. It also sends the `@name` actions of
    /// components to the instance (as `Ui::input` does). No cost while no
    /// document or component is loaded.
    pub fn filter_document_actions(&mut self, actions: &mut Vec<Action>) {
        self.route_component_actions(actions);
        self.filter_actions(actions);
    }

    /// Why the policy of the document in `container` does not let action
    /// `a` through (None: it does, or there is no such document).
    fn action_refusal(&self, container: NodeId, a: &Action) -> Option<String> {
        let doc = self.sandbox.docs.get(&container)?;
        let rule = doc.policy.actions.iter().find(|r| match r.name.strip_suffix('*') {
            Some(start) => a.name.starts_with(start),
            None => *r.name == *a.name,
        });
        match rule {
            None => Some("not in the policy's action list".to_string()),
            Some(r) if !r.payload.fits(&a.payload) => Some(format!("the payload is not {:?}", r.payload)),
            Some(_) => None,
        }
    }

    /// Note a dropped action: the list for tools, and a warning.
    fn action_blocked(&mut self, b: BlockedAction) {
        self.frame.warn(format!("document: action '{}' ({}) dropped: {}", b.name, b.event, b.reason));
        if self.sandbox.blocked.len() >= 256 {
            self.sandbox.blocked.remove(0);
        }
        self.sandbox.blocked.push(b);
    }

    /// Queue an action that the markup of document `doc` asked for, to
    /// wait for `take_actions`. The policy is asked here and not only in
    /// `filter_actions`, because that filter goes by the action's node as
    /// it is when the app takes the actions. By then the node can be gone
    /// (the document was replaced), and the node can be one of the app:
    /// the `on-load` and `on-error` of an `<include>` or a `<link>` at the
    /// top of a document are sent with the container as their node.
    /// `doc` None: markup of the app, queued as it is.
    pub(crate) fn queue_action_of(&mut self, doc: Option<NodeId>, a: Action) {
        // (an `@name` action is for the component around the node: it gets
        // its real name in `take_actions`, and is filtered there)
        if let Some(c) = doc.filter(|c| self.sandbox.docs.contains_key(c) && !a.name.starts_with('@'))
            && let Some(reason) = self.action_refusal(c, &a)
        {
            self.action_blocked(BlockedAction { document: c, node: a.node, name: a.name.to_string(), event: a.event, reason });
            return;
        }
        self.queue_action(a);
    }

    /// The document being built now (its container), if one is.
    pub(crate) fn document_being_built(&self) -> Option<NodeId> {
        self.sandbox.building.map(|b| b.doc)
    }

    // ---- building --------------------------------------------------------------------

    /// Build markup `text` (from `file`) into the document's container, or
    /// into an include node of the document. All of it is checked.
    pub(crate) fn build_document_file(&mut self, parent: NodeId, text: &str, file: Option<&str>) -> Result<(), String> {
        let container = if self.sandbox.docs.contains_key(&parent) { parent } else { self.document_of(parent).ok_or("not in a document")? };
        let (limits, used) = {
            let d = &self.sandbox.docs[&container];
            (d.policy.limits, d.nodes)
        };
        if text.len() > limits.markup_bytes {
            return Err(format!("the markup has {} bytes; the limit for this document is {}", text.len(), limits.markup_bytes));
        }
        // how deep `parent` is below the container
        let mut depth = 0;
        let mut cur = parent;
        while cur != container {
            depth += 1;
            cur = self.ctx.node(cur).and_then(|n| n.parent).ok_or("not in a document")?;
        }
        let parse_limits = rf_markup::ParseLimits { nodes: limits.nodes.saturating_sub(used), depth: limits.depth.saturating_sub(depth), style_bytes: limits.stylesheet_bytes };
        let name = file.unwrap_or("document");
        let join = |d: Vec<crate::Diagnostic>| d.iter().map(|d| format!("{name}:{d}")).collect::<Vec<_>>().join("; ");
        let mut doc = rf_markup::parse_document_limited(text, self.parse_options(), &parse_limits).map_err(join)?;
        if !doc.component_links.is_empty() || doc.nodes.iter().any(|n| n.tag() == Some("component")) {
            return Err(format!("{name}: a document that is not trusted cannot define components"));
        }
        // script sections: only the types the policy lists, and only in
        // the document's own file (script.rs)
        let mut scripts = None;
        if !doc.scripts.is_empty() {
            let blocks = std::mem::take(&mut doc.scripts);
            if parent != container {
                return Err(format!("{name}:{}: a <script> cannot be in an included file; put it in the document itself", blocks[0].tag_pos));
            }
            let pending = self.prepare_scripts(blocks, file, doc.html || self.html_preset(), Some(container)).map_err(join)?;
            scripts = Some(self.start_scripts(pending, None, container, Some(container)));
        }
        let saved = self.sandbox.building.replace(Building { doc: container, depth, count: true });
        let r = self.build_parsed_into(parent, doc, file);
        self.sandbox.building = saved;
        match (&r, scripts) {
            (Ok(()), Some(st)) => {
                self.scripts_built(st, container);
                self.scripts_ready();
            }
            (Err(_), Some(st)) => self.scripts_failed(st),
            _ => {}
        }
        r
    }

    /// Called for every node markup makes while a document is built: count
    /// it, and say why it is not allowed (None: it is).
    pub(crate) fn document_node(&mut self, tag: Option<&str>) -> Option<String> {
        let b = self.sandbox.building?;
        let doc = self.sandbox.docs.get_mut(&b.doc)?;
        if b.count {
            doc.nodes += 1;
            if doc.nodes > doc.policy.limits.nodes {
                return Some(format!("the document has more than {} nodes (the limit for this document)", doc.policy.limits.nodes));
            }
        }
        let tag = tag?;
        let builtin = rf_core::builtin::TYPES.iter().any(|t| t.name == tag);
        if !builtin && !doc.policy.elements.iter().any(|e| e == tag) {
            return Some(format!("<{tag}> is not allowed in this document (built-in elements and the policy's element list are)"));
        }
        None
    }

    /// Parse a file that the markup being built includes: with the
    /// document's limits when a sandboxed document is built. `depth`: how
    /// deep in the including file the include is.
    pub(crate) fn parse_included(&mut self, text: &str, depth: usize) -> Result<rf_markup::Document, Vec<crate::Diagnostic>> {
        let Some(b) = self.sandbox.building else { return rf_markup::parse_document_with(text, self.markup_options()) };
        let start = rf_markup::Pos { line: 1, col: 1 };
        let fail = |message: String| Err(vec![crate::Diagnostic { pos: start, message }]);
        let Some(doc) = self.sandbox.docs.get(&b.doc) else { return fail("the document is gone".into()) };
        let l = doc.policy.limits;
        if text.len() > l.markup_bytes {
            return fail(format!("the markup has {} bytes; the limit for this document is {}", text.len(), l.markup_bytes));
        }
        let limits = rf_markup::ParseLimits { nodes: l.nodes.saturating_sub(doc.nodes), depth: l.depth.saturating_sub(b.depth + depth), style_bytes: l.stylesheet_bytes };
        let parsed = rf_markup::parse_document_limited(text, self.parse_options(), &limits)?;
        if !parsed.component_links.is_empty() || parsed.nodes.iter().any(|n| n.tag() == Some("component")) {
            return fail("a document that is not trusted cannot define components".into());
        }
        Ok(parsed)
    }

    /// Why an attribute is not allowed in the document being built (None: it is).
    pub(crate) fn document_attr(&self, name: &str) -> Option<String> {
        let b = self.sandbox.building?;
        self.sandbox.docs.get(&b.doc)?;
        if name == "modal" {
            return Some("'modal' is not allowed in this document (it would make the app around it inert)".into());
        }
        None
    }

    /// Why the document being built may not read one of the signal
    /// paths `paths` (None: it may, or no document is being built).
    pub(crate) fn document_reads(&self, paths: &[&str]) -> Option<String> {
        let b = self.sandbox.building?;
        let doc = self.sandbox.docs.get(&b.doc)?;
        let bad = paths.iter().find(|p| !path_allowed(&doc.policy.data, p))?;
        Some(format!("{{{bad}}}: this document may not bind to that data path"))
    }

    /// Why the document being built may not write the signal `path`.
    pub(crate) fn document_writes(&self, path: &str) -> Option<String> {
        let b = self.sandbox.building?;
        let doc = self.sandbox.docs.get(&b.doc)?;
        (!path_allowed(&doc.policy.write, path)).then(|| format!("{{{path}}}: this document may not write that signal (the policy's write paths do not list it)"))
    }

    /// Why a handler (`on-click={a = b}`) of `node` may not run: the
    /// node is in a document whose policy does not list a path it reads
    /// or the path it writes. Checked when it runs, because a document
    /// can also write the action name of a handler as a plain attribute.
    /// `event`: the handler gets an event object, whose paths (`event.*`)
    /// are not signals.
    pub(crate) fn document_handler(&self, node: NodeId, e: &crate::expr::Expr, event: bool) -> Option<String> {
        if !self.sandbox.active() {
            return None;
        }
        let doc = self.sandbox.docs.get(&self.document_of(node)?)?;
        if let Some(bad) = e.names.iter().find(|p| !(event && p.starts_with("event.")) && !path_allowed(&doc.policy.data, p)) {
            return Some(format!("this document may not read the signal '{bad}'"));
        }
        let target = e.assign.as_deref().unwrap_or("");
        (!path_allowed(&doc.policy.write, target)).then(|| format!("this document may not write the signal '{target}'"))
    }

    /// Count one include of the document being built; Err over the limits.
    pub(crate) fn document_include(&mut self, chain_len: usize) -> Result<(), String> {
        let Some(b) = self.sandbox.building else { return Ok(()) };
        let Some(doc) = self.sandbox.docs.get_mut(&b.doc) else { return Ok(()) };
        doc.includes += 1;
        let l = &doc.policy.limits;
        if doc.includes > l.includes {
            return Err(format!("more than {} includes (the limit for this document)", l.includes));
        }
        if chain_len > l.include_depth {
            return Err(format!("includes nest more than {} deep (the limit for this document)", l.include_depth));
        }
        Ok(())
    }

    /// The document that `node` (an include node, an image) belongs to,
    /// also while it is being built and not attached yet.
    pub(crate) fn document_for(&self, node: NodeId) -> Option<NodeId> {
        if !self.sandbox.active() {
            return None;
        }
        self.document_of(node).or_else(|| {
            // not attached yet: nodes of a document have its container as host
            let h = self.ctx.node(node)?.host;
            self.sandbox.docs.contains_key(&h).then_some(h)
        })
    }

    /// Resolve a reference for a document: the path, checked by the policy.
    pub(crate) fn document_resolve(&self, container: NodeId, referrer: Option<&str>, href: &str, kind: RefKind) -> Result<String, String> {
        let doc = self.sandbox.docs.get(&container).ok_or("the document is gone")?;
        let href = href.trim();
        let from = referrer.or(doc.place.base.as_deref());
        let target = match from {
            Some(b) if is_url(b) => rf_http::join(b, href).map_err(|e| format!("'{href}': {e}"))?,
            _ if is_url(href) => href.to_string(),
            Some(_) => normalize_path(href).ok_or_else(|| format!("'{href}' is not a path inside the assets"))?,
            None => return Err(format!("'{href}': this document has no address, so it can load no files")),
        };
        allows(&doc.policy, &doc.place, &target, kind)?;
        Ok(target)
    }

    /// The check that a fetch for the document carries.
    pub(crate) fn document_fetch_check(&self, container: NodeId, kind: RefKind) -> Option<FetchCheck> {
        let doc = self.sandbox.docs.get(&container)?;
        Some(fetch_check(&doc.policy, &doc.place, kind))
    }

    /// Remember a stylesheet slot of the document (removed with it).
    pub(crate) fn document_slot(&mut self, container: NodeId, slot: &str) {
        if let Some(doc) = self.sandbox.docs.get_mut(&container)
            && !doc.slots.iter().any(|s| s == slot)
        {
            doc.slots.push(slot.to_string());
        }
    }

    /// Charge `bytes` of linked CSS to the document; false when over its limit.
    pub(crate) fn document_css_bytes(&mut self, container: NodeId, bytes: usize) -> bool {
        let Some(doc) = self.sandbox.docs.get_mut(&container) else { return false };
        doc.sheet_bytes = doc.sheet_bytes.saturating_add(bytes);
        doc.sheet_bytes <= doc.policy.limits.stylesheet_bytes
    }

    /// The pixel limit for the next image of the document; Err when its
    /// decoded bytes are used up.
    pub(crate) fn document_image_limit(&self, container: NodeId) -> Result<u64, String> {
        let doc = self.sandbox.docs.get(&container).ok_or("the document is gone")?;
        let l = &doc.policy.limits;
        let left = l.decoded_bytes.saturating_sub(doc.decoded_bytes) / 4;
        if left == 0 {
            return Err(format!("the images of this document use more than {} decoded bytes (its limit)", l.decoded_bytes));
        }
        Ok(l.image_pixels.min(left))
    }

    /// SVG text written inside the markup of the document being built (an
    /// `<svg>` with SVG elements inside, or `src="<svg ...>"`): parse it
    /// under the document's limits and keep it under a name of the
    /// document. Returns the name. The pictures inside the SVG count for
    /// the pixel limits, and the whole SVG for `decoded_bytes`, like an
    /// image file. Err: over a limit, or the SVG does not parse.
    pub(crate) fn document_svg(&mut self, source: &str) -> Result<String, String> {
        let container = self.document_being_built().ok_or("not in a document")?;
        let max_pixels = self.document_image_limit(container)?;
        let image = crate::VectorImage::parse_limited(source, max_pixels).map_err(|e| format!("{}:{}: {}", e.line, e.col, e.message))?;
        let bytes = image.memory_bytes();
        let doc = self.sandbox.docs.get_mut(&container).ok_or("the document is gone")?;
        let limit = doc.policy.limits.decoded_bytes;
        if doc.decoded_bytes.saturating_add(bytes) > limit {
            return Err(format!("the images of this document use more than {limit} decoded bytes (its limit)"));
        }
        doc.decoded_bytes += bytes;
        let name = format!("document-svg:{:x}:{}", doc.scope, doc.svgs.len());
        doc.svgs.push(name.clone());
        self.add_vector(&name, image);
        Ok(name)
    }

    /// An image of the document was decoded: count its bytes.
    pub(crate) fn document_image_loaded(&mut self, container: NodeId, name: &str) {
        let bytes = match self.image_size(name) {
            Some((w, h)) => w as u64 * h as u64 * 4 * (self.loader_frames(name) as u64).max(1),
            // an SVG: its paths and the pixels of the pictures inside it
            None => match self.vectors.get(name) {
                Ok(v) => v.memory_bytes(),
                Err(_) => return,
            },
        };
        if let Some(doc) = self.sandbox.docs.get_mut(&container)
            && !doc.counted.iter().any(|n| n == name)
        {
            doc.counted.push(name.to_string());
            doc.decoded_bytes = doc.decoded_bytes.saturating_add(bytes);
        }
    }
}

/// Does a policy's list of paths allow `path`? A row of a repeat of the
/// document (`item.x`) is its own.
fn path_allowed(list: &[String], path: &str) -> bool {
    path == "item" || path.starts_with("item.") || list.iter().any(|p| path == p || path.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('.')))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(base: Option<&str>, bundle: Option<&str>) -> Place {
        Place { base: base.map(str::to_string), bundle: bundle.map(str::to_string) }
    }

    /// The file rules, for every kind of document and every kind of load.
    #[test]
    fn the_file_rules_of_a_document() {
        let plain = DocumentPolicy::untrusted();
        let web = DocumentPolicy::untrusted().origins(OriginPolicy::same_origin().allow_origin("https://cdn.example"));
        let kinds = [RefKind::Include, RefKind::Style, RefKind::Image];
        let ok = |policy: &DocumentPolicy, place: &Place, target: &str, kind| allows(policy, place, target, kind).is_ok();

        // text without an address: nothing loads, under any policy
        let nowhere = place(None, None);
        for target in ["https://site.example/a.png", "http://127.0.0.1/a", "a.png", "dir/a.rfml", "file:///etc/passwd", "rfdoc1://b/a.rfml"] {
            for kind in kinds {
                assert!(!ok(&plain, &nowhere, target, kind), "{target}");
                assert!(!ok(&web, &nowhere, target, kind), "{target}");
            }
        }

        // a local document: its own folder, never the network without an origin policy
        let local = place(Some("downloads/page.rfml"), None);
        for kind in kinds {
            assert!(ok(&plain, &local, "downloads/part.rfml", kind));
            assert!(ok(&plain, &local, "downloads/deep/pic.png", kind));
            assert!(!ok(&plain, &local, "app/secret.rfml", kind));
            assert!(!ok(&plain, &local, "downloads2/x.rfml", kind));
            assert!(!ok(&plain, &local, "https://site.example/a.png", kind));
            assert!(!ok(&plain, &local, "http://192.168.1.1/a.png", kind));
            assert!(!ok(&plain, &local, "file:///etc/passwd", kind));
            assert!(!ok(&web, &local, "app/secret.rfml", kind));
        }
        assert!(ok(&web, &local, "https://cdn.example/a.png", RefKind::Image), "a listed origin loads with an origin policy");
        assert!(!ok(&web, &local, "https://cdn.example/a.rfml", RefKind::Include), "markup does not");

        // a remote document: its own origin; other origins only when listed
        let remote = place(Some("https://site.example/ui/page.rfml"), None);
        for kind in kinds {
            assert!(ok(&plain, &remote, "https://site.example/other/a", kind));
            assert!(ok(&web, &remote, "https://site.example/other/a", kind));
            assert!(!ok(&plain, &remote, "https://cdn.example/a", kind));
            assert!(!ok(&plain, &remote, "http://site.example/a", kind), "another scheme is another origin");
            assert!(!ok(&plain, &remote, "https://site.example:8443/a", kind), "another port is another origin");
            assert!(!ok(&plain, &remote, "a.png", kind));
            assert!(!ok(&web, &remote, "a.png", kind));
            assert!(!ok(&web, &remote, "file:///etc/passwd", kind));
        }
        assert!(ok(&web, &remote, "https://cdn.example/a.png", RefKind::Image));
        assert!(ok(&web, &remote, "https://cdn.example/a.css", RefKind::Style));
        assert!(!ok(&web, &remote, "https://cdn.example/a.rfml", RefKind::Include));

        // a bundle: only the document that came from it reads it
        let owner = place(Some("rfdocaa://b/page.rfml"), Some("rfdocaa"));
        let other = place(Some("rfdocbb://b/page.rfml"), Some("rfdocbb"));
        let claims = place(Some("rfdocaa://b/page.rfml"), None);
        let open = DocumentPolicy::untrusted().origins(OriginPolicy::same_origin().allow_scheme("rfdocaa").allow_origin("rfdocaa://b"));
        for kind in kinds {
            for policy in [&plain, &web, &open] {
                assert!(ok(policy, &owner, "rfdocaa://b/part.rfml", kind));
                assert!(!ok(policy, &other, "rfdocaa://b/part.rfml", kind), "another bundle document");
                assert!(!ok(policy, &claims, "rfdocaa://b/part.rfml", kind), "a document that only claims the address");
                assert!(!ok(policy, &local, "rfdocaa://b/part.rfml", kind));
                assert!(!ok(policy, &remote, "rfdocaa://b/part.rfml", kind));
                assert!(!ok(policy, &nowhere, "RFDOCAA://b/part.rfml", kind));
                assert!(!ok(policy, &owner, "https://site.example/a", kind), "a bundle document stays in its bundle");
                assert!(!ok(policy, &owner, "a.png", kind));
            }
        }
    }
}
