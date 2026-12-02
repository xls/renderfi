# Autofill

A web page tells the browser what a field holds with the HTML attribute
`autocomplete`: `autocomplete="email"`, `autocomplete="shipping
postal-code"`, `autocomplete="one-time-code"`. The browser then fills the
field in from what it knows. renderfi reads the same attribute on any
text field (also in plain RFML) and gives it to the system:

| where | what fills the field |
|---|---|
| iOS | the system keyboard: passwords, codes from messages, your contact card, addresses, cards. renderfi sets the field's `UITextContentType`. |
| Android | the autofill service (Google, a password manager). renderfi sets the field's autofill hint. |
| Linux, Windows, macOS | renderfi's own store, when the app turns it on: [The desktop store](#the-desktop-store). |
| the web | the browser has its own autofill: renderfi does nothing more. |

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

On the web the browser has its own autofill, and on iOS and Android the
system keyboard fills fields in: there the store keeps working, but no
list shows.

## `:autofill`

A field that autofill filled in matches the CSS pseudo-class `:autofill`
(and its older name `:-webkit-autofill`) until the user edits it, as in a
browser. Its property `autofilled` is true until then; code can set it
too.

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
