// Autofill on the web in a real browser: headless Chromium, driven
// through the DevTools protocol (chromium.mjs), with the probe
// examples/web_hello/src/autofill.rs (a sign-in form).
//
//   deno run --allow-all web/tests/autofill.mjs <folder of the build> [chromium]
//
// The web backend keeps a hidden <form> with one <input> per field of the
// form that is edited (crates/rf-platform/src/backend/web/mod.rs). The
// test checks, as a user and a browser do it:
// 1. A field without autocomplete takes text through the shared hidden
//    <textarea>, and there is no <form>.
// 2. A click on the user name field makes the <form>: an input per field
//    with the right type, autocomplete and readonly, over the drawn
//    field, and the user name's input has the keyboard focus.
// 3. Typed text (Input.insertText, key events, Backspace) reaches the
//    app's field, fast, with no lost or doubled letters.
// 4. A fill as a browser does it (a value and an `input` event, into an
//    input without the focus too) fills the app's fields and makes them
//    :autofill; a fill of the read-only input is put back.
// 5. Tab moves the app's focus, and the keyboard focus follows to the
//    password's input at once; End moves the caret there. A click on the note gives the focus back to the
//    <textarea>.
// 6. Enter sends the form: the probe takes it away, the page submits the
//    <form> (its `submit` event, stopped, so the page stays) and removes it.
// The browser's own fill and save popups cannot be tested headless: see
// the manual tests in docs/platforms/web.md.
//
// It fails on an error in the console, and stops the server and Chromium.

import { findChromium, mouseOf, openPage, sleep, until } from "./chromium.mjs";

const [folder, chromiumArg] = Deno.args;
if (!folder) {
  console.error("usage: autofill.mjs <build folder> [chromium]");
  Deno.exit(2);
}
const chromium = findChromium(chromiumArg);
if (!chromium) {
  console.log("autofill test: SKIPPED (no Chromium found)");
  Deno.exit(0);
}

let failed = false;
function fail(why) {
  console.error(`autofill test: ${why}`);
  failed = true;
}
function check(ok, why) {
  if (!ok) fail(why);
}

let session = null;
try {
  session = await openPage({ folder, chromium, W: 640, H: 400 });
  const { page, evaluate } = session;
  const lines = session.console;
  const { click } = mouseOf(session);

  // where the probe draws its fields
  const rects = {};
  await until("the fields' boxes", () => {
    for (const l of lines) {
      const m = /^rect (\w+) ([\d.]+) ([\d.]+) ([\d.]+) ([\d.]+)$/.exec(l.text);
      if (m) rects[m[1]] = { x: +m[2], y: +m[3], w: +m[4], h: +m[5] };
    }
    return rects.user && rects.pass && rects.note && rects.org;
  });
  const centre = (id) => [rects[id].x + rects[id].w / 2, rects[id].y + rects[id].h / 2];

  /** The probe's last state line, as an object. */
  const state = () => {
    const l = lines.findLast((c) => c.text.startsWith("state "));
    if (!l) return {};
    const out = {};
    for (const m of l.text.slice(6).matchAll(/(\w+)=(.*?)(?= \w+=|$)/g)) out[m[1]] = m[2];
    return out;
  };
  const waitState = async (what, f) => {
    try {
      return await until(what, () => f(state()), 5000);
    } catch {
      fail(`${what}: the app has ${JSON.stringify(state())}`);
    }
  };
  /** The hidden form and the focus, from the page. */
  const dom = () =>
    evaluate(`(() => {
      const form = document.querySelector("form");
      const a = document.activeElement;
      return {
        form: !!form,
        inputs: form ? [...form.querySelectorAll("input")].map((i) => {
          const r = i.getBoundingClientRect();
          return { id: i.id, type: i.type, autocomplete: i.getAttribute("autocomplete"), name: i.name, inputmode: i.getAttribute("inputmode"), readOnly: i.readOnly, value: i.value, rect: [r.x, r.y, r.width, r.height], opacity: getComputedStyle(form).opacity, events: getComputedStyle(i).pointerEvents };
        }) : [],
        active: a ? a.tagName + (a.tagName === "INPUT" && a.getAttribute("autocomplete") ? ":" + a.getAttribute("autocomplete") : "") : "none",
      };
    })()`);
  const key = async (key, code, vk, text) => {
    await page("Input.dispatchKeyEvent", { type: "keyDown", key, code, windowsVirtualKeyCode: vk, ...(text ? { text } : {}) });
    await page("Input.dispatchKeyEvent", { type: "keyUp", key, code, windowsVirtualKeyCode: vk });
  };
  await sleep(1000);

  // 1. the note: the shared text area, no form
  await click(...centre("note"));
  await waitState("the note is edited", (s) => s.editing === "note");
  let d = await dom();
  check(!d.form, "a field without autocomplete made a <form>");
  check(d.active === "TEXTAREA", `the note's keys go to ${d.active}, not the text area`);
  await page("Input.insertText", { text: "hi" });
  await waitState("the note has the typed text", (s) => s.note === "hi");

  // 2. the user name: the form, with an input per field
  await click(...centre("user"));
  await waitState("the user name is edited", (s) => s.editing === "user");
  d = await dom();
  check(d.form, "no <form> for the sign-in");
  const by = (ac) => d.inputs.find((i) => i.autocomplete === ac);
  const [org, user, pass] = [by("organization"), by("username"), by("current-password")];
  check(d.inputs.length === 3, `the form has ${d.inputs.length} inputs, not 3`);
  check(org?.readOnly && org?.value === "Example Inc" && org?.type === "text", `the read-only field: ${JSON.stringify(org)}`);
  check(user && !user.readOnly && user.type === "text" && user.name === "username", `the user name: ${JSON.stringify(user)}`);
  check(pass && pass.type === "password" && pass.name === "current-password", `the password: ${JSON.stringify(pass)}`);
  check(d.active === "INPUT:username", `the keyboard focus is on ${d.active}, not the user name's input`);
  if (user) {
    const r = rects.user;
    check(user.rect.every((v, i) => Math.abs(v - [r.x, r.y, r.w, r.h][i]) < 1.5), `the user name's input is at ${user.rect}, the field at ${JSON.stringify(r)}`);
    check(user.opacity !== "0" && Number(user.opacity) < 0.05 && user.events === "none", `the inputs are seen (opacity ${user.opacity}, pointer events ${user.events})`);
  }

  // 3. typing, fast: no wait between the keys
  for (const t of ["a", "d", "a"]) await page("Input.insertText", { text: t });
  await key("x", "KeyX", 88, "x");
  await key("y", "KeyY", 89, "y");
  await waitState("the typed user name", (s) => s.user === "adaxy");
  await key("Backspace", "Backspace", 8);
  await key("Backspace", "Backspace", 8);
  await waitState("the user name after Backspace", (s) => s.user === "ada");
  check(state().autofilled === "", `typed letters made a field :autofill (${state().autofilled})`);

  // 4. a fill as the browser does it: values and `input` events, the
  // password's input without the focus
  await evaluate(`(() => {
    const fill = (ac, v) => {
      const i = document.querySelector('form input[autocomplete="' + ac + '"]');
      i.value = v;
      i.dispatchEvent(new Event("input", { bubbles: true }));
      i.dispatchEvent(new Event("change", { bubbles: true }));
    };
    fill("username", "ada@example.org");
    fill("current-password", "secret");
    fill("organization", "Someone Else");
  })()`);
  await waitState("the filled login", (s) => s.user === "ada@example.org" && s.pass === "secret" && s.autofilled === "user,pass");
  d = await dom();
  check(by("organization")?.value === "Example Inc", `the read-only input kept "${by("organization")?.value}"`);

  // 5. Tab: the focus moves to the password's input; then the note's text area
  await key("Tab", "Tab", 9);
  await waitState("Tab to the password", (s) => s.editing === "pass");
  d = await dom();
  check(d.active === "INPUT:current-password", `after Tab the keyboard focus is on ${d.active}`);
  // (Tab selects all of it, as in a browser: End moves the caret in the
  // input, and the app's caret follows)
  await key("End", "End", 35);
  await page("Input.insertText", { text: "!" });
  await waitState("typed into the password", (s) => s.pass === "secret!" && s.autofilled === "user");
  await click(...centre("note"));
  await waitState("back to the note", (s) => s.editing === "note");
  d = await dom();
  check(d.active === "TEXTAREA", `the note's keys go to ${d.active}`);
  check(d.form, "the form went when the focus left it");
  await page("Input.insertText", { text: "!" });
  await waitState("the note takes text again", (s) => s.note === "hi!");

  // 6. Escape: the probe ends the form without "save"; the inputs are
  // emptied before they go
  await click(...centre("user"));
  await waitState("the user name again", (s) => s.editing === "user");
  await evaluate(`window.rfInputs = [...document.querySelectorAll("form input")]`);
  await key("Escape", "Escape", 27);
  try {
    await until("the probe's 'cancelled'", () => lines.some((l) => l.text === "cancelled"), 5000);
    await until("the form to go", async () => !(await dom()).form, 5000);
  } catch (e) {
    fail(`Escape: ${e.message}`);
  }
  const left = await evaluate(`window.rfInputs.map((i) => i.value + (i.isConnected ? " (still in the page)" : ""))`);
  check(left?.join(",") === ",,", `the inputs of a form that was not sent kept ${JSON.stringify(left)}`);
  check((await dom()).active === "TEXTAREA", "after Escape the keyboard focus left the text area");

  // 7. Enter in the password sends the form
  await click(...centre("pass"));
  await waitState("the password again", (s) => s.editing === "pass");
  await evaluate(`(() => {
    window.rfSubmits = [];
    document.querySelector("form").addEventListener("submit", (e) => window.rfSubmits.push({ prevented: e.defaultPrevented, values: [...e.target.querySelectorAll("input")].map((i) => i.value) }));
  })()`);
  await key("Enter", "Enter", 13, "\r");
  try {
    await until("the probe's 'submitted'", () => lines.some((l) => l.text === "submitted"), 5000);
  } catch {
    fail("Enter did not send the form");
  }
  await sleep(300);
  const submits = await evaluate("window.rfSubmits");
  check(submits?.length === 1, `the <form> got ${submits?.length} submit events, not 1`);
  check(submits?.[0]?.prevented, "the submit was not stopped (the page would navigate)");
  check(submits?.[0]?.values?.join(",") === "Example Inc,ada@example.org,secret!", `the submitted form had ${JSON.stringify(submits?.[0]?.values)}`);
  d = await dom();
  check(!d.form, "the <form> is still in the page after the submit");
  check(d.active === "TEXTAREA", `after the submit the keyboard focus is on ${d.active}`);
  check(await evaluate("location.pathname === '/' && !!document.querySelector('canvas')"), "the page navigated");

  for (const e of lines.filter((c) => c.type === "error" || c.type === "warning")) fail(`console: ${e.text}`);
  if (failed) {
    console.error("the console:");
    for (const c of lines) console.error(`  ${c.type}: ${c.text}`);
  }
} catch (e) {
  fail(e.message);
} finally {
  await session?.stop();
}
console.log(failed ? "autofill test: FAILED" : "autofill test: passed");
Deno.exit(failed ? 1 : 0);
