// A small DOM for the tests of the loader's own DOM host (`domHost` in
// renderfi.js): what renderfi.js uses, nothing more. Node or Deno; no
// browser. Used by access.mjs and touch.mjs.

class FakeNode {
  constructor(doc) {
    this.ownerDocument = doc;
    this.parentNode = null;
    this.childNodes = [];
    this.listeners = {};
  }
  get children() {
    return this.childNodes.filter((n) => n instanceof FakeElement);
  }
  get firstChild() {
    return this.childNodes[0] ?? null;
  }
  appendChild(n) {
    return this.insertBefore(n, null);
  }
  insertBefore(n, ref) {
    if (ref === n) ref = n.nextSibling;
    n.remove();
    const at = ref ? this.childNodes.indexOf(ref) : this.childNodes.length;
    if (at < 0) throw new Error("insertBefore: the reference is not a child");
    this.childNodes.splice(at, 0, n);
    n.parentNode = this;
    return n;
  }
  get nextSibling() {
    const kids = this.parentNode?.childNodes ?? [];
    return kids[kids.indexOf(this) + 1] ?? null;
  }
  remove() {
    const kids = this.parentNode?.childNodes;
    if (kids) kids.splice(kids.indexOf(this), 1);
    this.parentNode = null;
  }
  after(n) {
    this.parentNode.insertBefore(n, this.nextSibling);
  }
  contains(n) {
    for (; n; n = n.parentNode) if (n === this) return true;
    return false;
  }
  replaceChildren() {
    for (const c of [...this.childNodes]) c.remove();
  }
  get textContent() {
    return this.childNodes.map((c) => c.textContent).join("");
  }
  set textContent(t) {
    this.replaceChildren();
    if (t) this.appendChild(this.ownerDocument.createTextNode(t));
  }
  addEventListener(type, f) {
    (this.listeners[type] ??= []).push(f);
  }
  dispatchEvent(e) {
    e.target ??= this;
    for (let n = this; n; n = n.parentNode ?? (n === this.ownerDocument.body ? this.ownerDocument : null)) {
      for (const f of n.listeners[e.type] ?? []) f(e);
      if (!e.bubbles) break;
    }
    return !e.defaultPrevented;
  }
}

class FakeText extends FakeNode {
  constructor(doc, data) {
    super(doc);
    this.data = data;
  }
  get textContent() {
    return this.data;
  }
}

class FakeElement extends FakeNode {
  constructor(doc, tag) {
    super(doc);
    this.tagName = tag.toUpperCase();
    this.attrs = new Map();
    this.style = { cssText: "" };
    this.id = "";
    this.value = "";
    this.type = "";
    this.selectionStart = this.selectionEnd = 0;
  }
  setAttribute(k, v) {
    this.attrs.set(k, String(v));
  }
  getAttribute(k) {
    return this.attrs.get(k) ?? null;
  }
  removeAttribute(k) {
    this.attrs.delete(k);
  }
  focus() {
    if (["INPUT", "TEXTAREA", "BUTTON"].includes(this.tagName) || this.attrs.has("tabindex")) this.ownerDocument.moveFocus(this);
  }
  blur() {
    if (this.ownerDocument.activeElement === this) this.ownerDocument.moveFocus(this.ownerDocument.body);
  }
  setSelectionRange(a, b) {
    [this.selectionStart, this.selectionEnd] = [a, b];
  }
  setPointerCapture() {}
  getBoundingClientRect() {
    return { left: 0, top: 0, width: this.ownerDocument.width, height: this.ownerDocument.height };
  }
}

/** An event as `dispatchEvent` takes it, with `more` fields. */
export function event(type, more = {}) {
  return {
    type,
    bubbles: true,
    defaultPrevented: false,
    preventDefault() {
      this.defaultPrevented = true;
    },
    ...more,
  };
}

class FakeDocument extends FakeNode {
  constructor(width, height) {
    super(null);
    this.ownerDocument = this;
    this.width = width;
    this.height = height;
    this.body = new FakeElement(this, "body");
    this.activeElement = this.body;
    this.title = "";
  }
  createElement(tag) {
    return new FakeElement(this, tag);
  }
  createTextNode(data) {
    return new FakeText(this, data);
  }
  /** The focus moves, with the events a browser sends. */
  moveFocus(el) {
    const old = this.activeElement;
    if (old === el) return;
    old.dispatchEvent(event("focusout", { relatedTarget: el }));
    old.dispatchEvent(event("blur", { bubbles: false, relatedTarget: el }));
    this.activeElement = el;
    el.dispatchEvent(event("focus", { bubbles: false, relatedTarget: old }));
    el.dispatchEvent(event("focusin", { relatedTarget: old }));
  }
}

/** The media queries a desktop with a mouse answers with true. */
const DESKTOP = ["(pointer: fine)", "(hover: hover)", "(any-pointer: fine)", "(any-hover: hover)"];
/** The same for a phone: a finger only. */
export const PHONE = ["(pointer: coarse)", "(any-pointer: coarse)"];

/**
 * Make the fake DOM the page's (`document`, `window` and what renderfi.js
 * asks of them) with a canvas of `width` x `height` CSS pixels at (0, 0).
 * `media`: the media queries that hold (a desktop's by default, or `PHONE`).
 */
export function fakePage(width, height, media = DESKTOP) {
  const document = new FakeDocument(width, height);
  Object.assign(globalThis, {
    document,
    window: { devicePixelRatio: 1, innerWidth: width, innerHeight: height, addEventListener() {} },
    ResizeObserver: class {
      observe() {}
    },
    matchMedia: (q) => ({ matches: media.includes(q), addEventListener() {} }),
  });
  const canvas = document.createElement("canvas");
  document.body.appendChild(canvas);
  return { document, canvas };
}
