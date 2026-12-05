# Autofill

A web page tells the browser what a field holds with the HTML attribute
`autocomplete`: `autocomplete="email"`, `autocomplete="shipping
postal-code"`, `autocomplete="one-time-code"`. The browser then fills the
field in from what it knows. renderfi reads the same attribute on any
text field (also in plain RFML) and gives it to the system:

| where | what fills the field |
|---|---|
| iOS | the system keyboard: passwords, codes from messages, your contact card, addresses, cards. renderfi gives iOS a text field of its own for each field of the form, with the field's `UITextContentType`: [Whole forms on iOS, Android and the web](#whole-forms-on-ios-android-and-the-web). |
| Android | the autofill service (Google, a password manager). renderfi gives it the fields of the form with their autofill hints, and tells it when the form was sent. |
| Linux, Windows, macOS | renderfi's own store, when the app turns it on: [The desktop store](#the-desktop-store). |
| the web | the browser and its password manager: saved logins, addresses, cards. renderfi gives the page a hidden `<form>` with a real `<input>` for each field of the form, with the field's `autocomplete`: [On the web](#on-the-web). |

The showcase has a demo of all this: AutoFill, in the group Input
(`apps/showcase/assets/demos/input/autofill.rfml`). It has a sign-in
form, a sign-in in two steps, a form for a new account and an address
form. On the desktop it turns the store on.

## The attribute

`autocomplete` is read as the HTML standard reads it, in this order:

1. `section-<name>`, optional: fields of one section are filled together.
2. `shipping` or `billing`, optional.
3. `home`, `work`, `mobile`, `fax` or `pager`, optional, only before a
   phone, e-mail or chat field (`tel...`, `email`, `impp`).
4. the field name (the first column of the table below).
5. `webauthn`, optional: the field also takes a passkey.

`autocomplete="off"` turns autofill off for the field. `on`, an empty
value, or words that are not in this order (`autocomplete="zip"`) give
nothing to fill in: renderfi does not guess from the field's name. A
password field (`type="password"`) without `autocomplete` is a password
field for the system.

`rf_util::autofill::parse` reads the attribute; `Ui::text_input_hints`
gives the field name in `TextInputHints::autofill`.

## Whole forms on iOS, Android and the web

iOS, Android and browsers fill a login in only when they see the user
name field and the password field together, and they offer to save a new
login only when they see that the form was sent. So renderfi tells the system about
the whole form, not only about the field that has the focus.

```html
<form on-submit="sign-in">
  <input type="email" autocomplete="username"/>
  <input type="password" autocomplete="current-password"/>
  <button>Sign in</button>
</form>
```

- **The form.** While a field with a field name (or a password field) is
  edited, its form is what the system may fill in: the fields of the
  nearest `form` above it that have a field name, and the form's password
  fields. Without a `form`, the nearest node with the attribute
  `autofill-group="true"` is the form; without that, the field is alone.
  As in a browser, a read-only field is part of the form, and so is a
  field that is not shown (`display: none`, or moved off the screen): the
  system reads its text and puts nothing into it. Disabled fields are left
  out, and so is `<input type="hidden">`, which is no text field. The form
  stays the system's while it is on the screen, also when the focus goes
  to a button.
- **Filling in.** iOS shows the saved logins, the code from a message or
  your contact card above its keyboard; Android shows the values of its
  autofill service next to the field; a browser shows its list under the
  field. What the user picks is put into the
  fields as if it were typed: each field sends `on-change`, the edit can be
  undone, `max-length` holds, and the field matches
  [`:autofill`](#autofill).
- **Saving.** When a `submit` action comes from the form (Enter in a
  field, a submit button, `form:submit`) and the form then goes away
  (removed from the tree, or `display: none`), the system may offer to
  save the values: iOS asks "Save password?", Android's autofill service
  and the browser ask the same. A form that goes away without a submit is forgotten. A
  form that stays after a submit (a wrong password) is not saved yet.
- **An app that sends the values itself** (a plain button with
  `on-click`, no `form`) says when the sign-in went through:

```rust
// from: crates/rf-app/tests/autofill.rs#finish
    // the sign-in went through, and a button of the app sent it (not a
    // submit of the form): the system may offer to save the login
    ui.finish_autofill(true);
```

  `ui.finish_autofill(false)` forgets the values (the user gave up). In C
  it is `rfFinishAutofill(context, save)`. After it, no new form starts
  until another field is edited. On the desktop the call does nothing.
- **A sign-in in two steps** (the user name on one page, the password on
  the next) is two forms. Give the second one the user name again, as web
  pages do: a field with `autocomplete="username"` that holds it, with
  `readonly`, shown or not. The system then sees the user name next to
  the password, offers the right login, and saves both. Without it the
  password is saved alone.

```html
<form on-submit="sign-in">
  <input autocomplete="username" text="ada@example.org" readonly="true" style="display: none"/>
  <input type="password" autocomplete="current-password"/>
  <button>Sign in</button>
</form>
```
- **iOS wants to know the web site** of the login to offer its saved
  passwords: the app's associated domain (`webcredentials:`), which
  `scripts/build_ios.sh --associated-domain` adds, see
  [credentials.md](credentials.md). Without it iOS offers only the key
  button that opens all passwords.

How it works: `Ui::autofill_form` makes the form (the fields with their
boxes, texts and hints, as `rf_util::autofill::FormState`), rf-app gives
it to the window after each frame (`Window::set_autofill`), and the
window sends `Event::Autofill` when the system changed a field
(rf-app gives it to the UI as `Input::Autofill`, the same as
`Ui::autofill_input`). It goes the way of every input: an app whose
`WindowUi::input` takes the actions gets the field's `on-change` there,
as for a typed key. An app with a loop of its own does the same three
calls. On iOS the window keeps a hidden `UITextField` for each
field at the field's box, and the one of the edited field takes the
keyboard, so the user types into the system's field and renderfi's field
shows the same text; see [ios.md](../platforms/ios.md). The web does
the same with hidden `<input>` elements: [On the web](#on-the-web). On Android the
fields are the virtual children of the activity's text view
(`onProvideAutofillVirtualStructure`); typing stays renderfi's. On iOS
this covers fields of one line with a field name that iOS knows (the
table below); a text area, and a field name with "no" in the iOS column,
stay renderfi's own text input.

### On the web

While a field with a field name (or a password field) is edited, the page
has a hidden `<form>` with one `<input>` for each field of the form. The
browser and its password manager (Chrome's, Safari's, an extension) see a
real sign-in form:

- Each input lies over the field that renderfi draws, with the field's
  box (CSS pixels), its `autocomplete` field name (also as its `name`), a
  `type` (`password` for a password, `tel`, `url`, `search`, else `text`;
  an e-mail field is `type="text"` with `inputmode="email"`, because the
  caret of a `type="email"` input cannot be set by a script), its
  `inputmode`, `autocapitalize`, `autocorrect`, `spellcheck`,
  `enterkeyhint` and text. A read-only field gets a `readonly` input: the
  browser reads it, and a fill that aims at it is put back.
- The inputs cannot be seen (opacity 0.01, clear text and caret) but are
  not `display: none` or `visibility: hidden`, so the browser counts them
  as shown and puts its list under the field. They take no clicks: the
  canvas gets them, and renderfi places the caret.
- The input of the edited field has the keyboard focus instead of the
  hidden text area of the page. It does the editing itself: letters,
  Backspace, the arrows, select all, copy, cut, paste, undo, and the IME.
  After each change its text and caret go to renderfi's field, which
  shows them. What the browser fills into any input of the form comes the
  same way. Tab, Enter, Escape, the function keys and the other shortcuts
  (Ctrl or Command with a key) still reach the app as key events.
- When renderfi's focus moves to another field of the form (Tab, a
  click), the keyboard focus moves to that field's input at once, from
  input to input, so the keyboard on a phone stays up. A field without a
  field name takes the keys through the hidden text area, as before.
- When a sent form ends (see **Saving** above), the page submits the
  `<form>` (`requestSubmit`; the `submit` event is stopped, so the page
  does not go anywhere) and then removes it: Chrome and Safari offer to
  save the password then. A form that ends without a submit is emptied
  first, so nothing is offered.

`web/tests/autofill.mjs` (run by `scripts/test_web_browser.sh`) checks
this in a headless Chromium: the inputs and their attributes, typed text,
a fill as the browser does it, Tab, Escape and the submit. The browser's
own list and its "Save password?" do not show in a headless browser: try
them by hand (the list "Autofill by hand" in [web.md](../platforms/web.md)).

## The field names on iOS and Android

Every field name of the HTML standard, with the iOS content type and the
Android hint it becomes. "no": that system has no such kind of field, so
nothing fills it there. iOS 17 brought the card and birthday types: an
older iOS fills nothing in those fields. On Android, the hints are
`View.AUTOFILL_HINT_*` values where Android has one, else the values of
androidx's `HintConstants`.

| field name | iOS | Android |
|---|---|---|
| `name` | `UITextContentTypeName` | `name` |
| `honorific-prefix` | `UITextContentTypeNamePrefix` | `personNamePrefix` |
| `given-name` | `UITextContentTypeGivenName` | `personGivenName` |
| `additional-name` | `UITextContentTypeMiddleName` | `personMiddleName` |
| `family-name` | `UITextContentTypeFamilyName` | `personFamilyName` |
| `honorific-suffix` | `UITextContentTypeNameSuffix` | `personNameSuffix` |
| `nickname` | `UITextContentTypeNickname` | no |
| `username` | `UITextContentTypeUsername` | `username` |
| `new-password` | `UITextContentTypeNewPassword` | `newPassword` |
| `current-password` | `UITextContentTypePassword` | `password` |
| `one-time-code` | `UITextContentTypeOneTimeCode` | `smsOTPCode` |
| `organization-title` | `UITextContentTypeJobTitle` | no |
| `organization` | `UITextContentTypeOrganizationName` | no |
| `street-address` | `UITextContentTypeFullStreetAddress` | `streetAddress` |
| `address-line1` | `UITextContentTypeStreetAddressLine1` | `streetAddress` |
| `address-line2` | `UITextContentTypeStreetAddressLine2` | `extendedAddress` |
| `address-line3` | no | no |
| `address-level4` | no | no |
| `address-level3` | `UITextContentTypeSublocality` | `dependentLocality` |
| `address-level2` | `UITextContentTypeAddressCity` | `addressLocality` |
| `address-level1` | `UITextContentTypeAddressState` | `addressRegion` |
| `country` | no (iOS has only the country's name, not its code) | `addressCountry` |
| `country-name` | `UITextContentTypeCountryName` | `addressCountry` |
| `postal-code` | `UITextContentTypePostalCode` | `postalCode` |
| `cc-name` | `UITextContentTypeCreditCardName` (iOS 17) | no |
| `cc-given-name` | `UITextContentTypeCreditCardGivenName` (iOS 17) | no |
| `cc-additional-name` | `UITextContentTypeCreditCardMiddleName` (iOS 17) | no |
| `cc-family-name` | `UITextContentTypeCreditCardFamilyName` (iOS 17) | no |
| `cc-number` | `UITextContentTypeCreditCardNumber` | `creditCardNumber` |
| `cc-exp` | `UITextContentTypeCreditCardExpiration` (iOS 17) | `creditCardExpirationDate` |
| `cc-exp-month` | `UITextContentTypeCreditCardExpirationMonth` (iOS 17) | `creditCardExpirationMonth` |
| `cc-exp-year` | `UITextContentTypeCreditCardExpirationYear` (iOS 17) | `creditCardExpirationYear` |
| `cc-csc` | `UITextContentTypeCreditCardSecurityCode` (iOS 17) | `creditCardSecurityCode` |
| `cc-type` | `UITextContentTypeCreditCardType` (iOS 17) | no |
| `transaction-currency` | no | no |
| `transaction-amount` | no | no |
| `language` | no | no |
| `bday` | `UITextContentTypeBirthdate` (iOS 17) | `birthDateFull` |
| `bday-day` | `UITextContentTypeBirthdateDay` (iOS 17) | `birthDateDay` |
| `bday-month` | `UITextContentTypeBirthdateMonth` (iOS 17) | `birthDateMonth` |
| `bday-year` | `UITextContentTypeBirthdateYear` (iOS 17) | `birthDateYear` |
| `sex` | no | `gender` |
| `url` | `UITextContentTypeURL` | no |
| `photo` | no | no |
| `tel` | `UITextContentTypeTelephoneNumber` | `phone` |
| `tel-country-code` | no | `phoneCountryCode` |
| `tel-national` | no | `phoneNational` |
| `tel-area-code` | no | no |
| `tel-local` | no | no |
| `tel-local-prefix` | no | no |
| `tel-local-suffix` | no | no |
| `tel-extension` | no | no |
| `email` | `UITextContentTypeEmailAddress` | `emailAddress` |
| `impp` | no | no |

The table is `rf_util::autofill::FIELDS`. A test checks each row against
the values of Apple's and Android's documentation, and against this page.

## The desktop store

Linux, Windows and macOS have no autofill that reaches an app's own
fields. renderfi has a store for them, as a browser does. It is off by
default: turn on the Cargo feature `autofill` of rf-widgets (it turns on
the feature of the same name in rf-services), then give the widgets a
store:

```rust
// from: crates/rf-widgets/tests/autofill.rs#turn-on
    // the entries are kept in a secret store: the system's in an app
    // (`rf_services::credentials::SystemStore`), here one in memory
    let store = Autofill::open(vault.clone(), "org.example.Shop");
    widgets.set_autofill(ui, Some(store));
```

Then, in fields with an `autocomplete` field name:

```html
<box>
  <input autocomplete="shipping name"/>
  <input autocomplete="shipping street-address"/>
  <input autocomplete="shipping postal-code"/>
  <input autocomplete="email"/>
</box>
```

- **What is kept.** When a form is sent (its `submit` action, or
  rf-app-kit's `form:submit`), or a field sends `submit` (Enter, with
  `on-submit`), the values of its fields go into the store: one entry per
  group (the `section-*` name and `shipping` or `billing`). An entry that
  has the same values takes in the new ones and counts one more use.
  Never kept: password fields, `current-password`, `new-password`,
  `one-time-code`, `cc-number`, `cc-exp` and its parts, `cc-csc`,
  `cc-type`, `transaction-*`, and fields with `autocomplete="off"`.
- **What shows.** While a field is typed in, a list under it shows the
  kept values that start with the typed text (or have a word that does),
  ignoring case: the ones of the same group first, then the most used, then
  the newest. An empty field shows them all.
- **Keys and the mouse.** Down and Up move through the list (Down opens it
  again after Escape), Enter or a click takes a value, Escape closes the
  list, Shift+Delete takes the highlighted value out of the store. Enter
  with nothing highlighted is the field's own Enter (the form is sent).
- **A pick fills the set.** The field gets the value, and every empty
  field of the same form and group gets its value from the same entry: a
  whole address at once. A name fills `given-name` and `family-name`, a
  street fills `address-line1` and `address-line2`, and the other way
  round. Each filled field sends its `on-change` and gets `autofilled`.
- **Clearing.** `widgets.autofill()` gives the store: `clear()` takes
  every entry away, `forget(field_name, value)` one value.

The store writes every change at once to a secret store
(`rf_services::SecretStore`, see [credentials.md](credentials.md)): in an
app the system's (`credentials::SystemStore`, feature `credentials`: the
Keychain, the Credential Manager, the Secret Service), which encrypts the
entries at rest. They are one secret, with the service
`<app id>.autofill` and the account `entries`. A `MemoryStore` keeps them
only while the app runs, and in tests.

On the web, iOS and Android the browser or the system fills fields in
([Whole forms on iOS, Android and the web](#whole-forms-on-ios-android-and-the-web)):
there the store keeps working, but no list shows.

## `:autofill`

A field that autofill filled in matches the CSS pseudo-class `:autofill`
(and its older name `:-webkit-autofill`) until the user edits it, as in a
browser. Its property `autofilled` is true until then; code can set it
too.

On iOS, Android and the web the system does not say who put a text into
a field. renderfi sets `autofilled` when the system changes a field that
does not have the focus, and when more than one character comes into the
edited field at once (a saved login, a code from a message). On iOS and
the web a paste and dictated words come the same way, so they count as
filled in too.

```css
input:autofill { background-color: #fff6c8 }
```

## The macOS contact card

On macOS the list can offer the user's own contact card ("Me" in
Contacts) too: call `Services::me_card()` (rf-services, feature
`autofill`). The first call asks the user for access to the contacts; the
app's `Info.plist` must have `NSContactsUsageDescription` (the text the
system shows), else macOS stops the app. The answer is
`Event::Contact { fields, .. }`: the card's name and its parts, the
organization and job title, the first e-mail address, phone number and
postal address, as (field name, value) pairs. Give them to the store with
`widgets.autofill().unwrap().set_contact(fields)`. The card is offered
after the kept entries and is never stored. On other systems the request
fails (`Event::Failed`); iOS offers the card in its keyboard by itself.
