# Logins and secrets

An app that signs in keeps the user's login, a token or a key. It should
not write them to a plain file. renderfi gives four parts for this:

1. **The store**: keep, read, remove and list the app's own secrets in the
   system's store (the Keychain, the Credential Manager, the Secret
   Service, the Android Keystore).
2. **The password picker**: one call asks the system to let the user pick
   a saved password of the app's website (iOS, macOS, Android).
3. **Sign in with Face ID**: a secret that only the user's face or finger
   opens (Face ID, Touch ID, Optic ID, Android's `BiometricPrompt`).
4. **Password managers**: 1Password, Bitwarden, KeePassXC and the system's
   autofill find renderfi's text fields and password fields through the
   accessibility tree, and fill them.

All of it is in `rf-services`. The store, the picker and the system's
secrets behind biometry are behind the Cargo feature `credentials`;
without it an app has none of that code. The C library always has them.

## The store

`SecretStore` is one interface with four calls. A secret has a
**service** (what it is for: the app's id, a part of the app, or a
website's domain) and an **account** (the user name). The secret is bytes;
a password is its UTF-8 bytes.

| call | what it does |
|---|---|
| `set(service, account, secret)` | keeps the secret, in place of the one kept before |
| `get(service, account)` | the secret, or `None` |
| `delete(service, account)` | removes it; `false` when there was none |
| `list(service)` | the accounts that have a secret for the service, sorted |

There are two stores:

- `rf_services::credentials::SystemStore`: the system's store.
- `rf_services::MemoryStore`: in the process only, lost when it ends. Use
  it in tests, and on systems that have no store.

Write the app's code against `&dyn SecretStore`, so the tests give it a
`MemoryStore` and never touch the user's keychain:

```rust
// from: crates/rf-services/examples/credentials.rs#login
/// The login part of an app. It takes any `SecretStore`: the system's in
/// the app, a `MemoryStore` in tests.
pub struct Login<'a> {
    store: &'a dyn SecretStore,
    service: String,
    picking: Option<RequestId>,
    /// The signed-in account.
    pub account: Option<String>,
}

impl<'a> Login<'a> {
    pub fn new(store: &'a dyn SecretStore, service: &str) -> Login<'a> {
        Login { store, service: service.into(), picking: None, account: None }
    }

    /// After a sign-in worked: keep the password for the next start.
    pub fn remember(&mut self, account: &str, password: &str) -> Result<(), rf_services::Error> {
        self.store.set(&self.service, account, password.as_bytes())?;
        self.account = Some(account.into());
        Ok(())
    }

    /// At the start: the first saved login, if there is one.
    pub fn saved(&self) -> Result<Option<(String, Vec<u8>)>, rf_services::Error> {
        let Some(account) = self.store.list(&self.service)?.into_iter().next() else { return Ok(None) };
        Ok(self.store.get(&self.service, &account)?.map(|secret| (account, secret)))
    }

    /// Sign out: forget the password.
    pub fn forget(&mut self) -> Result<(), rf_services::Error> {
        if let Some(a) = self.account.take() {
            self.store.delete(&self.service, &a)?;
        }
        Ok(())
    }

    /// The "Use a saved password" button: the system's picker, where
    /// there is one (`rf_services::can_pick_password`).
    pub fn pick(&mut self, services: &mut Services) {
        self.picking = Some(services.pick_password(ParentWindow::None));
    }

    /// An event of the services: the picked login fills the form.
    pub fn event(&mut self, e: &Event) -> Option<(String, String)> {
        match e {
            Event::Password { request, account, password } if Some(*request) == self.picking && !account.is_empty() => {
                self.picking = None;
                Some((account.clone(), password.as_str()?.to_string()))
            }
            Event::Password { request, .. } | Event::Failed { request, .. } if Some(*request) == self.picking => {
                self.picking = None;
                None
            }
            _ => None,
        }
    }
}
```

### Where the secrets go

| system | store |
|---|---|
| macOS, iOS | The Keychain. `Kind::App` (the default) is a generic password with the service and the account. `Kind::Web` (`SystemStore::web()`) is an internet password of the domain, with the protocol https: the Passwords app and Safari show it and fill it too. `access_group` shares items between the apps of one team (the `keychain-access-groups` entitlement); on macOS that needs the data protection keychain, so a signed app. Without an access group, macOS keeps the items in the user's login keychain, which works for programs that are not signed (`cargo run`). |
| Windows | The Credential Manager: generic credentials of the user, kept on this computer (not roamed). The target name is `service/account`. Windows keeps at most 2560 bytes of secret. |
| Linux | The Secret Service (GNOME Keyring, KWallet, KeePassXC) through libsecret 0.19 or newer, opened at run time. Items have the schema `org.renderfi.Secret` and the attributes `service` and `account`. A read may make the keyring ask the user to unlock it; `list` never does. Without libsecret or without a Secret Service the calls fail: renderfi never writes secrets to plain files. `collection` picks the collection for new items (`session` is in memory until the user logs out). |
| Android | An AES-256 key in the Android Keystore (alias `renderfi.secrets`, made at the first use; the key never leaves the keystore). Each secret is a file in the app's private folder (`$HOME/.rf-secrets`), sealed with AES-GCM; the service and the account are bound to it. Android removes the files with the app. Auto Backup copies the files but not the key, so a backup cannot be opened on another phone: leave `.rf-secrets` out of the backup. The sealing is in `crates/rf-platform/android/com/renderfi/Secrets.java`, which `scripts/build_android.sh` puts in every APK. |
| the web | None: the calls fail. Keep a token in the page's storage or a cookie, as a web app does. |

Each call goes to the store at once and may wait for it (another process,
or the user unlocking the keyring). Call it off the UI thread when that
matters, or at the start before the window opens.

A secret that the app reads stays in its memory. `rf_services::Secret`
holds bytes that `{:?}` does not show and that are overwritten with zeros
when it is dropped; `rf_services::wipe` overwrites a buffer of your own.

### From C and the bindings

The functions of the group `credentials` take an `RfCredentialInfo`:
`store` (`RF_CREDENTIAL_STORE_SYSTEM`, or `RF_CREDENTIAL_STORE_MEMORY` for
tests), `kind` (`RF_CREDENTIAL_KIND_APP` or `RF_CREDENTIAL_KIND_WEB`),
`service`, `account`, `label` (what the password manager shows) and
`accessGroup` (Apple).

| function | result |
|---|---|
| `rfSetCredential(pInfo, pSecret, secretLength)` | `RF_SUCCESS`, or `RF_ERROR_IO` when the store cannot be used (`rfGetLastError` says why) |
| `rfGetCredential(pInfo, &pSecret, &length)` | `RF_SUCCESS`, or `RF_EMPTY` when there is none. The bytes are valid until the next `rfGetCredential` on the thread; then they are overwritten with zeros |
| `rfRemoveCredential(pInfo)` | `RF_SUCCESS`, or `RF_EMPTY` when there was none |
| `rfListCredentials(pInfo, &pAccounts, &length)` | the accounts of the service, sorted, one per line |

They need no context and no app, and work on any thread. In the bindings
they are `credentials.set`, `credentials.get`, `credentials.remove` and
`credentials.list`. The test `credentials_are_set_read_listed_and_removed`
in `crates/rf-capi/tests/app.rs` uses the memory store.

## The password picker

`services.pick_password(parent)` shows the system's sheet with the saved
passwords of the app's website. The user picks one, or cancels. The
answer is `Event::Password { request, account, password }`; both are
empty when the user cancelled or had no saved password. `password` is a
`Secret`. Put the login into the form, or sign in at once.

In C: `rfRequestPassword(app, window, &request)`. The answer is
`RF_APP_EVENT_PASSWORD_CHOSEN` with the account in `text` and the password
in `secret` (zeroed at the next `rfNextAppEvent`), or
`RF_APP_EVENT_REQUEST_FAILED`.

| system | picker |
|---|---|
| macOS 10.15, iOS 13 and later | `ASAuthorizationController` with an `ASAuthorizationPasswordProvider` request. On macOS the sheet shows on `parent` (else on the key window). |
| Android 14 and later | The Credential Manager of the platform, with a password option (`Passwords.java`). |
| Android 13 and older | Only with androidx.credentials in the APK (see below). |
| Windows, Linux, the web | None: the answer is `Event::Failed` at once. |

`rf_services::can_pick_password()` (C: `rfCanRequestPassword`) says if
there is a picker; show the button only then. The feature `credentials`
must be on.

Passkeys (`ASAuthorizationPlatformPublicKeyCredentialProvider` on Apple
systems, the public key option of the Credential Manager on Android) use
the same calls. They are not wrapped yet.

### The app's website: Apple

The system shows only the passwords of domains that the app and the
website both claim.

1. The app has the Associated Domains entitlement
   (`com.apple.developer.associated-domains`) with
   `webcredentials:example.com`. `scripts/build_ios.sh` adds it with
   `--associated-domain example.com` (repeat it for more domains). A
   device build needs a provisioning profile whose App ID has the
   Associated Domains capability (turn it on in the developer account).
   On macOS, sign the app bundle with an entitlements file that has the
   same array (`codesign --entitlements app.entitlements`); it needs a
   provisioning profile too.
2. The website serves `https://example.com/.well-known/apple-app-site-association`
   (no file extension, `application/json`, no redirect), with the app's
   team id and bundle id:

```text
{
  "webcredentials": {
    "apps": ["ABCDE12345.com.example.notes"]
  }
}
```

Apple's servers fetch the file when the app is installed and keep it for
a while. While you develop, `webcredentials:example.com?mode=developer`
fetches it directly from the site (turn on Associated Domains Development
in the developer settings of the device).

### The app's website: Android

1. The website serves `https://example.com/.well-known/assetlinks.json`
   with the app's package name and the SHA-256 fingerprint of the
   certificate that signs the APK:

```text
[{
  "relation": ["delegate_permission/common.get_login_creds"],
  "target": {
    "namespace": "android_app",
    "package_name": "com.example.notes",
    "sha256_cert_fingerprints": ["14:6D:E9:83:C5:73:06:50:D8:EE:B9:95:2F:34:FC:64:16:A0:83:42:E6:1D:BE:A8:8A:04:96:B2:3F:CF:44:E5"]
  }
}]
```

   `apksigner verify --print-certs out/android/<app>.apk` prints the
   fingerprint (as hex without colons; put a colon after every two
   digits). The debug keystore of `scripts/build_android.sh` has another
   fingerprint than the release key: list both while you develop.
2. The app names the website. `scripts/build_android.sh --associated-domain example.com`
   adds the `asset_statements` entry to the manifest and the string
   resource it points at:

```text
<meta-data android:name="asset_statements" android:resource="@string/asset_statements"/>
<string name="asset_statements" translatable="false">[{\"include\": \"https://example.com/.well-known/assetlinks.json\"}]</string>
```

On Android 14 and later the picker needs nothing more. For Android 13 and
older, the androidx.credentials library must be in the APK: download the
`.aar` files of `androidx.credentials:credentials` and
`androidx.credentials:credentials-play-services-auth` and the libraries
they need (`kotlin-stdlib`, `kotlinx-coroutines-core`, the Play services
parts) from Google's Maven repository, and give each one with `--jar`:

```sh
scripts/build_android.sh showcase --associated-domain example.com --jar libs/credentials-1.3.0.aar --jar libs/kotlin-stdlib-2.0.0.jar
```

`--jar` takes only the classes of an `.aar`; its resources and manifest
entries are not merged (the script has no Gradle). The Play services part
needs those, so before Android 14 a build with Gradle is the safe way.
`Passwords.java` finds androidx by reflection and uses it when it is
there.

## Sign in with Face ID

The app signs in once with the password, then keeps its token behind the
user's face or finger. The next time, a "Sign in with Face ID" button
reads the token: the system asks the user, and only a pass gives it.

`services.biometric(&info)` does it all. `BiometricInfo` has `op`
(`BiometricOp`), `service`, `account`, `secret` (for a set) and `reason`
(for a get: the text the prompt shows). The request runs on a worker
thread, so a prompt never blocks the UI. The answer is
`Event::Biometric { request, answer }`, or `Event::Failed` with why.

| op | prompt | answer (`BiometricAnswer`) |
|---|---|---|
| `Status` | never | `Status(BiometricStatus { biometry, saved })`: what the device has, and if a secret is kept |
| `Set` | no | `Saved` |
| `Get` | yes, with `reason` | `Secret(secret)`, `Cancelled`, or `Missing` (none is kept, or the user enrolled another face or finger, which makes it unusable) |
| `Delete` | no | `Deleted`, or `Missing` when there was none |

`Biometry` is `None`, `FaceId`, `TouchId` or `OpticId` on Apple systems,
`Fingerprint`, `Face`, `Iris` or `Strong` (more than one kind) on
Android. It is `None` when nothing is enrolled. Show the button only when
`biometry` is not `None` and `saved` is true.

```rust
// from: crates/rf-services/examples/credentials.rs#face-id
/// "Sign in with Face ID": the app's token stays behind the user's face
/// or finger. Each call starts a request; the services run it on a worker
/// thread (a prompt never blocks the UI), and the answers come as events.
#[derive(Default)]
pub struct FaceId {
    /// What the device has, and if a token is kept: show the button only
    /// when `biometry` is not `None` and `saved` is true.
    pub status: BiometricStatus,
    asking: Option<RequestId>,
}

const SERVICE: &str = "org.example.Notes";

impl FaceId {
    /// At the start: ask what the device has (never prompts).
    pub fn check(&mut self, services: &mut Services, account: &str) {
        services.biometric(&BiometricInfo::status(SERVICE, account));
    }

    /// After a sign-in with the password: keep the token (no prompt).
    pub fn keep(&mut self, services: &mut Services, account: &str, token: &str) {
        services.biometric(&BiometricInfo::set(SERVICE, account, token));
    }

    /// The "Sign in with Face ID" button: the system asks the user.
    pub fn sign_in(&mut self, services: &mut Services, account: &str) {
        self.asking = Some(services.biometric(&BiometricInfo::get(SERVICE, account, "Sign in to Notes")));
    }

    /// Sign out: the token goes.
    pub fn forget(&mut self, services: &mut Services, account: &str) {
        services.biometric(&BiometricInfo::delete(SERVICE, account));
        self.status.saved = false;
    }

    /// An event of the services: the token, when the user passed.
    pub fn event(&mut self, e: &Event) -> Option<Secret> {
        match e {
            Event::Biometric { answer: BiometricAnswer::Status(status), .. } => {
                self.status = *status;
                None
            }
            Event::Biometric { answer: BiometricAnswer::Saved, .. } => {
                self.status.saved = true;
                None
            }
            Event::Biometric { request, answer } if Some(*request) == self.asking => {
                self.asking = None;
                match answer {
                    BiometricAnswer::Secret(token) => Some(token.clone()),
                    // the token is gone (another finger was enrolled): sign
                    // in with the password again
                    BiometricAnswer::Missing => {
                        self.status.saved = false;
                        None
                    }
                    // cancelled: the password form stays
                    _ => None,
                }
            }
            Event::Failed { request, .. } if Some(*request) == self.asking => {
                self.asking = None;
                None
            }
            _ => None,
        }
    }
}
```

A secret of a service and account is one item: a biometric set replaces a
plain secret of the store, and the store's `delete` (C:
`rfRemoveCredential`) removes a secret behind biometry too.

### Where it is kept

| system | how |
|---|---|
| iOS, macOS | A generic password of the Keychain with an access control of `biometryCurrentSet`, kept only while the device has a passcode, on this device only (`kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly`). A get passes an `LAContext` with the reason to `SecItemCopyMatching`, which shows the prompt. The status uses an `LAContext` that does not allow a prompt. iOS needs `NSFaceIDUsageDescription` in the `Info.plist`: `RF_IOS_FACE_ID="Notes uses Face ID to sign you in." scripts/build_ios.sh ...` writes it. On macOS (Touch ID) the item is in the data protection keychain, so the app must be signed (with an application identifier); `cargo run` gets an error. |
| Android 11 and later | A key pair of the Android Keystore for each service and account. Only `BiometricPrompt` with strong biometry unlocks its private key, once per use, and the keystore makes it invalid when the user enrolls another face or finger. The public key needs no prompt, so a set shows none: the secret is sealed with a new AES key (AES-GCM), and that key with the public key (RSA-OAEP). The files are in `$HOME/.rf-secrets-bio`. `scripts/build_android.sh` adds the `USE_BIOMETRIC` permission (granted at install) and `Biometrics.java`. |
| Windows, Linux, the web | None: the biometry is `None`, a set and a get fail, a delete gives `Missing`. Windows Hello (`KeyCredentialManager`) is a WinRT API that renderfi does not reach yet. |

### Tests

The tests never touch the user's keychain. Give the services a
`FakeBiometrics`: a device with the biometry you name, whose prompt ends
as the test says.

```rust
// from: crates/rf-services/examples/credentials.rs#face-id-test
    #[test]
    fn a_cancelled_face_id_keeps_the_password_form() {
        let fake = Arc::new(FakeBiometrics::new(Biometry::FaceId));
        let mut services = Services::new(Options::new("org.example.Notes", "Notes"));
        services.set_biometric_store(fake.clone());
        let mut face_id = FaceId::default();
        face_id.keep(&mut services, "ada", "token");
        events(&mut services, &mut face_id);
        assert!(face_id.status.saved);

        fake.answer_next(rf_services::FakePrompt::Cancel); // the next prompt is cancelled
        face_id.sign_in(&mut services, "ada");
        assert_eq!(events(&mut services, &mut face_id), None);
        face_id.sign_in(&mut services, "ada"); // this one passes
        assert_eq!(events(&mut services, &mut face_id), Some("token".into()));
        assert_eq!(fake.prompts(), ["Sign in to Notes", "Sign in to Notes"]);
    }
```

`FakePrompt::Pass` is the default; `FakePrompt::Fail(text)` makes the
get fail with that text. The test `biometric_requests_answer_from_a_worker`
in `crates/rf-services/src/lib.rs` runs status, set, get (pass, cancel,
fail, missing) and delete this way. The checks on a device are in the
part "Secrets behind Face ID" of [iOS](../platforms/ios.md) and
"Secrets behind biometry" of [Android](../platforms/android.md).

### From C and the bindings

`rfBiometric(app, &info, &request)` with an `RfBiometricInfo`: `op`
(`RF_BIOMETRIC_OP_STATUS`, `_SET`, `_GET`, `_DELETE`), `store`
(`RF_CREDENTIAL_STORE_SYSTEM`, or `RF_CREDENTIAL_STORE_MEMORY`: a fake
device with `RF_BIOMETRY_STRONG` whose prompt the user always passes),
`service`, `account`, `pSecret`, `reason`, `label` and `accessGroup`. The
answer is `RF_APP_EVENT_BIOMETRIC` with the same request id:
`biometric` says what it is (`RF_BIOMETRIC_RESULT_STATUS`, `_SAVED`,
`_SECRET`, `_DELETED`, `_CANCELLED`, `_MISSING`), `biometry` and `saved`
come with a status, `secret` with a get (zeroed at the next
`rfNextAppEvent`). A failure is `RF_APP_EVENT_REQUEST_FAILED`. The test
`rf_biometric_answers_with_app_events` in `crates/rf-capi/tests/app.rs`
uses the memory store.

## Password managers fill renderfi's fields

1Password, Bitwarden, KeePassXC's auto-type and the systems' own autofill
find the fields of other apps through the accessibility API. renderfi's
text fields (`input`, the HTML preset's `<input>` and `<textarea>`) give
them:

- the role (a text field; a password field is a protected one: `IsPassword`
  in UI Automation, the role `PASSWORD_TEXT` in AT-SPI, the subrole
  `AXSecureTextField` on macOS, `type="password"` in the page's hidden copy
  on the web),
- the name (the field's `label`, a `<label for>`, the label before it, or
  its placeholder),
- the value (for a password field only one dot per character, never the
  text),
- whether it can be written (not `disabled`, not `readonly`),
- the action that sets the value (`ValuePattern.SetValue`,
  `EditableText.SetTextContents`, `setAccessibilityValue`).

A value set through accessibility works like a paste over the whole text:
the field sends the same `on-change` action as typing does, with the new
text, so the app's form state follows. The bridge starts only when the
system says that assistive software runs (see [app-loop.md](app-loop.md#screen-readers)).
The tests are in `crates/rf-access/tests/passwords.rs`.
