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
