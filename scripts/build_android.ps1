# Build a renderfi app for Android as an APK, and run it in the emulator or
# on a device. Needs the Android SDK (platform-tools, build-tools, a
# platform, the NDK; the emulator and a system image for --sim) and a JDK.
# Twins: build_android.sh, build_android.cmd.
#
#   scripts\build_android.ps1 <package> [options]     (or a binary, or the folder)
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\build_android.ps1 showcase --sim --run
#
#   --sim            the emulator (the default): a running one, else the
#                    AVD of RF_ANDROID_AVD (else the first one), started
#                    in a window
#   --headless       with --sim: start the emulator without a window (for
#                    agents and CI)
#   --device         the device connected over adb
#   --bin <name>     the binary of the package (when it has several)
#   --profile <p>    release (the default), dist or slim
#   --features <f>   Cargo features of the package
#   --abi <abi>      arm64-v8a (the default) or x86_64 (an Intel emulator)
#   --associated-domain <domain>
#                    the app's website, for the system's password picker:
#                    the manifest gets the asset_statements entry that
#                    points at https://<domain>/.well-known/assetlinks.json
#                    (repeat it for more than one; docs/guide/credentials.md)
#   --jar <file>     a .jar or .aar library whose classes go into the APK
#                    (repeat it): androidx.credentials and what it needs,
#                    for the password picker before Android 14. Only the
#                    classes are taken; resources and manifest entries of
#                    an .aar are not
#   --run            install and start the app
#   --log            with --run: show what the app prints (logcat)
#
# The APK is out\android\<bin>.apk.
#
# The program is linked as lib<bin>.so that exports `main` and
# `ANativeActivity_onCreate` (rf-platform): Android's NativeActivity loads
# it and the app's own main runs (docs/platforms/android.md).
#
# Environment:
#   ANDROID_HOME        the SDK (default: ANDROID_SDK_ROOT, else
#                       %LOCALAPPDATA%\Android\Sdk)
#   RF_ANDROID_NDK      the NDK (default: the newest in %ANDROID_HOME%\ndk)
#   RF_ANDROID_ID       the package id (default: com.renderfi.<bin>)
#   RF_ANDROID_NAME     the name under the icon (default: <bin>)
#   RF_ANDROID_MIN      the oldest API level (default 30)
#   RF_ANDROID_AVD      --sim: the AVD to start when no emulator runs
#   RF_ANDROID_SERIAL   the adb serial to use (default: the first that fits)
#   RF_ANDROID_KEYSTORE the signing keystore (default: the debug keystore,
#                       %USERPROFILE%\.android\debug.keystore, made when missing)
#   RF_ANDROID_RES      the app's icon as a res folder, as Android Studio
#                       makes it: mipmap-*/ic_launcher.png (and
#                       ic_launcher_round.png, ic_launcher_foreground.png),
#                       mipmap-anydpi-v26/ic_launcher.xml (the adaptive
#                       icon), values/ic_launcher_background.xml. aapt2
#                       compiles all its files into the APK. The manifest
#                       gets android:icon="@mipmap/ic_launcher", and
#                       android:roundIcon="@mipmap/ic_launcher_round" when
#                       the folder has it
#   RF_ANDROID_ICON     the app's icon as one square PNG of at least 192 x
#                       192 pixels: it is scaled to mipmap-mdpi 48, hdpi 72,
#                       xhdpi 96, xxhdpi 144 and xxxhdpi 192 (ic_launcher.png)
#                       by rf-image's png_icon example (built with cargo).
#                       Set RF_ANDROID_RES or RF_ANDROID_ICON, not both.
#                       Without them the app has the system's default icon
#   RF_ANDROID_TARGET_DIR  the Cargo target folder of the Android build
#                       (default: the project's target folder, then android)
#   RF_*                with --run, the other RF_ variables are given to
#                       the app (through the system properties
#                       debug.renderfi.env and debug.renderfi.env2, 91
#                       bytes each, which rf-platform reads)
#
# On Windows the tools are the Windows ones: the NDK's
# toolchains\llvm\prebuilt\windows-x86_64 (clang as <triple><min>-clang.cmd),
# and build-tools' aapt2.exe, d8.bat, zipalign.exe and apksigner.bat. The
# JDK (javac, keytool) comes from JAVA_HOME or PATH. Python 3 is needed for
# scripts\cargo_bin.py. The APK is filled with .NET's zip, not `zip`.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

# cargo runs in the current folder: the renderfi workspace or an app's own
# project (out\ goes there too); the helpers come from renderfi's scripts
$scripts = $PSScriptRoot
$root = Split-Path -Parent $PSScriptRoot
$here = (Get-Location).Path

function Show-Usage([int]$Code) {
    $lines = @(Get-Content -LiteralPath $PSCommandPath)
    foreach ($line in $lines[1..($lines.Count - 1)]) {
        if ($line -like "Set-StrictMode*") { break }
        $text = $line -replace "^# ?", ""
        if ($Code -eq 0) { Write-Output $text } else { Write-Err $text }
    }
    exit $Code
}

# a path as a full path (relative to the folder the script runs in)
function Get-Full([string]$Path) {
    return [IO.Path]::GetFullPath((Join-Path $here $Path))
}

# the newest name in a folder (by the numbers in the names: 9 < 10)
function Get-Newest([string]$Folder) {
    if (-not (Test-Path -LiteralPath $Folder)) { return "" }
    $names = @(Get-ChildItem -LiteralPath $Folder -Name)
    if ($names.Count -eq 0) { return "" }
    $sorted = @($names | Sort-Object { [regex]::Replace($_, '\d+', { param($m) $m.Value.PadLeft(10, '0') }) })
    return [string]$sorted[$sorted.Count - 1]
}

# a program of the JDK: in JAVA_HOME\bin, else on PATH
function Find-Java([string]$Name) {
    if ($env:JAVA_HOME) {
        $path = Join-Path $env:JAVA_HOME "bin\$Name.exe"
        if (Test-Path -LiteralPath $path) { return $path }
    }
    $path = Find-Program "$Name.exe"
    if ($path) { return $path }
    Write-Err "build_android: no $Name (install a JDK, set JAVA_HOME)"
    exit 1
}

# write a text file as UTF-8 without a byte order mark
function Write-Text([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding($false)))
}

# add files to a zip, stored and not compressed: a list of (file, name in the zip)
function Add-ToZip([string]$Zip, $Pairs) {
    $archive = [IO.Compression.ZipFile]::Open($Zip, [IO.Compression.ZipArchiveMode]::Update)
    try {
        foreach ($pair in $Pairs) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $pair[0], $pair[1], [IO.Compression.CompressionLevel]::NoCompression)
        }
    } finally {
        $archive.Dispose()
    }
}

$argv = @(Get-ArgList $args)
$package = ""
$kind = "sim"
$bin = ""
$profile_name = "release"
$features = ""
$abi = "arm64-v8a"
$domains = @()
$jars = @()
$run = $false
$log = $false
$headless = $false
$i = 0
while ($i -lt $argv.Count) {
    $a = $argv[$i]
    if ($a -eq "--sim") { $kind = "sim" }
    elseif ($a -eq "--device") { $kind = "device" }
    elseif ($a -eq "--bin") { $i++; if ($i -ge $argv.Count) { Show-Usage 2 }; $bin = $argv[$i] }
    elseif ($a -eq "--profile") { $i++; if ($i -ge $argv.Count) { Show-Usage 2 }; $profile_name = $argv[$i] }
    elseif ($a -eq "--features") { $i++; if ($i -ge $argv.Count) { Show-Usage 2 }; $features = $argv[$i] }
    elseif ($a -eq "--abi") { $i++; if ($i -ge $argv.Count) { Show-Usage 2 }; $abi = $argv[$i] }
    elseif ($a -eq "--associated-domain") { $i++; if ($i -ge $argv.Count) { Show-Usage 2 }; $domains += $argv[$i] }
    elseif ($a -eq "--jar") { $i++; if ($i -ge $argv.Count) { Show-Usage 2 }; $jars += (Get-Full $argv[$i]) }
    elseif ($a -eq "--run") { $run = $true }
    elseif ($a -eq "--log") { $log = $true; $run = $true }
    elseif ($a -eq "--headless") { $headless = $true }
    elseif ($a -eq "-h" -or $a -eq "--help") { Show-Usage 0 }
    elseif ($a.StartsWith("-")) { Write-Err "build_android: unknown option $a"; Show-Usage 2 }
    else { $package = $a }
    $i++
}
if (-not $package -and -not $bin) { Show-Usage 2 }

# the package and the binary as cargo finds them: a package, a binary or a
# folder (web-3d, web_3d, examples\web_3d), or only --bin
$python = Get-Python
if (-not $python) { Write-Err "build_android: Python 3 is needed (scripts\cargo_bin.py)"; exit 1 }
$finder = Join-Path $scripts "cargo_bin.py"
if ($package) { $finder_args = @($finder, $package, $bin) } else { $finder_args = @($finder, $bin) }
if ($package -and -not $bin) { $finder_args = @($finder, $package) }
Push-Location $here
try {
    $found = @(& $python $finder_args)
    if ($LASTEXITCODE -ne 0) { exit 1 }
} finally {
    Pop-Location
}
$parts = @(([string]$found[$found.Count - 1]).Trim() -split '\s+', 3)
if ($parts.Count -lt 3) { Write-Err "build_android: cargo_bin.py gave no package"; exit 1 }
$package = $parts[0]
$bin = $parts[1]
$target_dir = $parts[2]

# --- the SDK, the NDK and the tools ------------------------------------------
$hostname = "windows-x86_64"
$sdk = $env:ANDROID_HOME
if (-not $sdk) { $sdk = $env:ANDROID_SDK_ROOT }
if (-not $sdk) { $sdk = Join-Path $env:LOCALAPPDATA "Android\Sdk" }
if (-not (Test-Path -LiteralPath $sdk -PathType Container)) {
    Write-Err "build_android: no Android SDK at $sdk (set ANDROID_HOME)"
    exit 1
}
$ndk = $env:RF_ANDROID_NDK
if (-not $ndk) { $ndk = Join-Path $sdk ("ndk\" + (Get-Newest (Join-Path $sdk "ndk"))) }
$build_tools = Join-Path $sdk ("build-tools\" + (Get-Newest (Join-Path $sdk "build-tools")))
$platform = Join-Path $sdk ("platforms\" + (Get-Newest (Join-Path $sdk "platforms")))
$adb = Join-Path $sdk "platform-tools\adb.exe"
$tc = Join-Path $ndk "toolchains\llvm\prebuilt\$hostname\bin"
$aapt2 = Join-Path $build_tools "aapt2.exe"
foreach ($need in @($tc, $aapt2, (Join-Path $platform "android.jar"))) {
    if (-not (Test-Path -LiteralPath $need)) {
        Write-Err "build_android: missing $need (install it with sdkmanager)"
        exit 1
    }
}
$min = "30"
if ($env:RF_ANDROID_MIN) { $min = $env:RF_ANDROID_MIN }
if ($abi -eq "arm64-v8a") { $target = "aarch64-linux-android" }
elseif ($abi -eq "x86_64") { $target = "x86_64-linux-android" }
else { Write-Err "build_android: unknown ABI $abi"; exit 2 }
$installed = @(Invoke-Quiet rustup @("target", "list", "--installed"))
if ($installed -notcontains $target) {
    Write-Err "build_android: the Rust target $target is missing: rustup target add $target"
    exit 1
}
$lib = $bin.Replace("-", "_")
$app_id = "com.renderfi.$lib"
if ($env:RF_ANDROID_ID) { $app_id = $env:RF_ANDROID_ID }
$name = $bin
if ($env:RF_ANDROID_NAME) { $name = $env:RF_ANDROID_NAME }

# --- the app's icon: RF_ANDROID_RES or RF_ANDROID_ICON --------------------------
# (before the build: the icon tool is built for this computer, without the
# Android flags below)
$work = Join-Path $here "out\android\$bin"
if (Test-Path -LiteralPath $work) { Remove-Item -Recurse -Force -LiteralPath $work }
New-Item -ItemType Directory -Force -Path (Join-Path $work "lib\$abi") | Out-Null
$res_dir = $env:RF_ANDROID_RES
$icon = $env:RF_ANDROID_ICON
if ($res_dir -and $icon) {
    Write-Err "build_android: set RF_ANDROID_RES or RF_ANDROID_ICON, not both"
    exit 2
}
if ($res_dir) {
    $res_full = Get-Full $res_dir
    if (-not (Test-Path -LiteralPath $res_full -PathType Container)) {
        Write-Err "build_android: RF_ANDROID_RES: $res_dir is not a folder"
        exit 1
    }
    New-Item -ItemType Directory -Force -Path (Join-Path $work "res") | Out-Null
    Copy-Item -Recurse -Force -Path (Join-Path $res_full "*") -Destination (Join-Path $work "res")
}
if ($icon) {
    $icon_full = Get-Full $icon
    if (-not (Test-Path -LiteralPath $icon_full -PathType Leaf)) {
        Write-Err "build_android: RF_ANDROID_ICON: $icon is not a file"
        exit 1
    }
    foreach ($d in "mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi") {
        New-Item -ItemType Directory -Force -Path (Join-Path $work "res\mipmap-$d") | Out-Null
    }
    Write-Output "== the icon: $icon"
    $scale = @("run", "--quiet", "--release", "--manifest-path", (Join-Path $root "Cargo.toml"),
        "-p", "rf-image", "--example", "png_icon", "--", "scale", $icon_full)
    $sizes = @(@(48, "mdpi"), @(72, "hdpi"), @(96, "xhdpi"), @(144, "xxhdpi"), @(192, "xxxhdpi"))
    foreach ($s in $sizes) {
        $scale += @([string]$s[0], (Join-Path $work ("res\mipmap-" + $s[1] + "\ic_launcher.png")))
    }
    Push-Location $here
    try {
        Invoke-WithEnv @{ CARGO_TARGET_DIR = $target_dir } { Invoke-Tool cargo $scale }
    } finally {
        Pop-Location
    }
}
# whether a mipmap folder of the res folder has the resource $Resource
function Test-Mipmap([string]$Resource) {
    $folders = @(Get-ChildItem -Path (Join-Path $work "res") -Directory -Filter "mipmap*" -ErrorAction SilentlyContinue)
    foreach ($folder in $folders) {
        if (@(Get-ChildItem -Path $folder.FullName -File -Filter "$Resource.*").Count -gt 0) { return $true }
    }
    return $false
}
$icon_attrs = ""
if (Test-Mipmap "ic_launcher") {
    $icon_attrs = ' android:icon="@mipmap/ic_launcher"'
    if (Test-Mipmap "ic_launcher_round") {
        $icon_attrs += ' android:roundIcon="@mipmap/ic_launcher_round"'
    }
} elseif ($res_dir) {
    Write-Err "build_android: RF_ANDROID_RES: $res_dir has no mipmap*/ic_launcher (name the res folder itself)"
    exit 1
}

# --- build: the program as lib<bin>.so ----------------------------------------
$upper = $target.ToUpperInvariant().Replace("-", "_")
$under = $target.Replace("-", "_")
$clang = Join-Path $tc "$target$min-clang.cmd"
[Environment]::SetEnvironmentVariable("CARGO_TARGET_${upper}_LINKER", $clang)
[Environment]::SetEnvironmentVariable("CC_$under", $clang)
[Environment]::SetEnvironmentVariable("AR_$under", (Join-Path $tc "llvm-ar.exe"))
# a shared object that exports the entry points (see the top)
# (rustc also passes -pie for a program; with -shared clang warns that it
# is unused: -Wno-unused-command-line-argument keeps the build quiet)
$flags = "-C link-arg=-Wno-unused-command-line-argument -C link-arg=-shared -C link-arg=-Wl,-soname,lib$lib.so -C link-arg=-Wl,--export-dynamic-symbol=main -C link-arg=-Wl,-u,ANativeActivity_onCreate -C link-arg=-Wl,--export-dynamic-symbol=ANativeActivity_onCreate"
$old_flags = [Environment]::GetEnvironmentVariable("RUSTFLAGS")
$env:RUSTFLAGS = "$old_flags $flags"
# its own target folder: these flags would build everything again elsewhere
$cargo_target = Join-Path $target_dir "android"
if ($env:RF_ANDROID_TARGET_DIR) { $cargo_target = $env:RF_ANDROID_TARGET_DIR }
$env:CARGO_TARGET_DIR = $cargo_target
Write-Output "== cargo build -p $package ($target, $profile_name)"
$cargs = @("build", "--profile", $profile_name, "--target", $target, "-p", $package, "--bin", $bin)
if ($features) { $cargs += @("--features", $features) }
Push-Location $here
try {
    Invoke-Tool cargo $cargs
} finally {
    Pop-Location
}
$dir = $profile_name
if ($profile_name -eq "dev") { $dir = "debug" }
$so = Join-Path $cargo_target "$target\$dir\$bin"
if (-not (Test-Path -LiteralPath $so -PathType Leaf)) {
    Write-Err "build_android: $so was not made"
    exit 1
}
$syms = @(Invoke-Quiet (Join-Path $tc "llvm-readelf.exe") @("--dyn-syms", $so))
if (@($syms | Where-Object { ([string]$_) -match ' ANativeActivity_onCreate\s*$' }).Count -eq 0) {
    Write-Err "build_android: $so does not export ANativeActivity_onCreate (rf-platform not linked?)"
    exit 1
}

# --- the APK ------------------------------------------------------------------
$stripped = Join-Path $work "lib\$abi\lib$lib.so"
Invoke-Tool (Join-Path $tc "llvm-strip.exe") @("--strip-debug", "-o", $stripped, $so)
# --associated-domain: the app's websites (Digital Asset Links), as a
# string resource that the manifest's asset_statements entry names
$assets_meta = ""
if ($domains.Count -gt 0) {
    $items = @()
    foreach ($d in $domains) {
        $items += ('{\"include\": \"https://' + $d + '/.well-known/assetlinks.json\"}')
    }
    $statements = $items -join ", "
    New-Item -ItemType Directory -Force -Path (Join-Path $work "res\values") | Out-Null
    # (a name of its own: the folder of RF_ANDROID_RES may have a strings.xml)
    $xml = "<?xml version=`"1.0`" encoding=`"utf-8`"?>`n<resources>`n    <string name=`"asset_statements`" translatable=`"false`">[" + $statements + "]</string>`n</resources>`n"
    Write-Text (Join-Path $work "res\values\renderfi_asset_statements.xml") $xml
    $assets_meta = '<meta-data android:name="asset_statements" android:resource="@string/asset_statements"/>'
}
# the resources (the icon, the asset statements), compiled one file at a
# time (resource file names have no spaces; hidden files are skipped)
$compiled = @()
if (Test-Path -LiteralPath (Join-Path $work "res")) {
    New-Item -ItemType Directory -Force -Path (Join-Path $work "compiled") | Out-Null
    $files = @(Get-ChildItem -Path (Join-Path $work "res") -Recurse -File | Where-Object { -not $_.Name.StartsWith(".") } | Sort-Object FullName)
    foreach ($f in $files) {
        Invoke-Tool $aapt2 @("compile", "-o", (Join-Path $work "compiled"), $f.FullName)
    }
    $compiled = @(Get-ChildItem -Path (Join-Path $work "compiled") -Filter "*.flat" | Sort-Object FullName | ForEach-Object { $_.FullName })
}
$manifest = @"
<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="$app_id" android:versionCode="1" android:versionName="0.1">
    <uses-sdk android:minSdkVersion="$min" android:targetSdkVersion="35"/>
    <!-- Vulkan 1.3 when the device has it; the app falls back otherwise -->
    <uses-feature android:name="android.hardware.vulkan.version" android:version="0x403000" android:required="false"/>
    <uses-permission android:name="android.permission.INTERNET"/>
    <uses-permission android:name="android.permission.VIBRATE"/>
    <uses-permission android:name="android.permission.RECORD_AUDIO"/>
    <!-- rf-services' notifications (Android 13+ asks the user at the first one) -->
    <uses-permission android:name="android.permission.POST_NOTIFICATIONS"/>
    <!-- rf-services' secrets behind biometry (BiometricPrompt; granted at
         install, no question to the user) -->
    <uses-permission android:name="android.permission.USE_BIOMETRIC"/>
    <!-- usesCleartextTraffic: http:// works, as on the other systems
         (rf-net sends it through Java, which refuses it by default) -->
    <application android:label="$name"$icon_attrs android:hasCode="true" android:extractNativeLibs="false"
        android:usesCleartextTraffic="true"
        android:theme="@android:style/Theme.DeviceDefault.NoActionBar">
        <!-- the app's files for other apps, as content:// URLs with a grant
             (opening and sharing a file: crates/rf-platform/android/com/renderfi/Files.java) -->
        <provider android:name="com.renderfi.Files" android:authorities="${app_id}.files"
            android:exported="false" android:grantUriPermissions="true"/>
        <!-- the app's websites for the password picker (--associated-domain) -->
        $assets_meta
        <!-- one activity for the app's whole life: no new one on a turn,
             a size change or a dark mode switch (the app gets Resized);
             singleTask: a click on a notification comes to onNewIntent -->
        <activity android:name="com.renderfi.RenderfiActivity" android:exported="true"
            android:launchMode="singleTask"
            android:configChanges="orientation|screenSize|smallestScreenSize|screenLayout|keyboard|keyboardHidden|navigation|uiMode|density|fontScale|layoutDirection|locale"
            android:windowSoftInputMode="adjustResize">
            <meta-data android:name="android.app.lib_name" android:value="$lib"/>
            <intent-filter>
                <action android:name="android.intent.action.MAIN"/>
                <category android:name="android.intent.category.LAUNCHER"/>
            </intent-filter>
        </activity>
    </application>
</manifest>
"@
Write-Text (Join-Path $work "AndroidManifest.xml") ($manifest -replace "`r`n", "`n")
$base_apk = Join-Path $work "base.apk"
Invoke-Tool $aapt2 (@("link", "-o", $base_apk, "--manifest", (Join-Path $work "AndroidManifest.xml"), "-I", (Join-Path $platform "android.jar")) + $compiled)
# the Java side: RenderfiActivity (crates/rf-platform/android), as classes.dex
# every Java file of the activity's folder (the activity and its helpers)
Push-Location $here
try {
    $dirs = @(& $python $finder "--dir" "rf-platform")
    if ($LASTEXITCODE -ne 0) { exit 1 }
} finally {
    Pop-Location
}
$platform_dir = ([string]$dirs[$dirs.Count - 1]).Trim()
$java_src = @(Get-ChildItem -Path (Join-Path $platform_dir "android") -Recurse -Filter "*.java" | Sort-Object FullName | ForEach-Object { $_.FullName })
New-Item -ItemType Directory -Force -Path (Join-Path $work "classes") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $work "dex") | Out-Null
Invoke-Tool (Find-Java "javac") (@("-nowarn", "--release", "11", "-classpath", (Join-Path $platform "android.jar"), "-d", (Join-Path $work "classes")) + $java_src)
# --jar: the classes of the libraries (an .aar's classes.jar)
$lib_jars = @()
foreach ($j in $jars) {
    if ($j.EndsWith(".aar")) {
        $out = Join-Path $work ("aar\" + [IO.Path]::GetFileNameWithoutExtension($j))
        New-Item -ItemType Directory -Force -Path $out | Out-Null
        $zip = [IO.Compression.ZipFile]::OpenRead($j)
        try {
            $entry = $zip.GetEntry("classes.jar")
            if ($entry) { [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $out "classes.jar"), $true) }
        } finally {
            $zip.Dispose()
        }
        $lib_jars += (Join-Path $out "classes.jar")
    } else {
        $lib_jars += $j
    }
}
$class_files = @(Get-ChildItem -Path (Join-Path $work "classes") -Recurse -Filter "*.class" | Sort-Object FullName | ForEach-Object { $_.FullName })
Invoke-Tool (Join-Path $build_tools "d8.bat") (@("--min-api", $min, "--lib", (Join-Path $platform "android.jar"), "--output", (Join-Path $work "dex")) + $class_files + $lib_jars)
# the dex file, and the library stored, not compressed (extractNativeLibs
# false), then aligned to 16 KB pages
$pairs = @()
$pairs += , @((Join-Path $work "dex\classes.dex"), "classes.dex")
$pairs += , @($stripped, "lib/$abi/lib$lib.so")
Add-ToZip $base_apk $pairs
$aligned = Join-Path $work "aligned.apk"
Invoke-Tool (Join-Path $build_tools "zipalign.exe") @("-f", "-P", "16", "4", $base_apk, $aligned)
$keystore = Join-Path $env:USERPROFILE ".android\debug.keystore"
if ($env:RF_ANDROID_KEYSTORE) { $keystore = $env:RF_ANDROID_KEYSTORE }
if (-not (Test-Path -LiteralPath $keystore -PathType Leaf)) {
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $keystore) | Out-Null
    [void](Invoke-Quiet (Find-Java "keytool") @("-genkeypair", "-keystore", $keystore, "-storepass", "android", "-keypass", "android",
        "-alias", "androiddebugkey", "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000",
        "-dname", "CN=Android Debug,O=Android,C=US"))
    if ($LASTEXITCODE -ne 0) { Write-Err "build_android: keytool could not make $keystore"; exit 1 }
}
$apk = "out\android\$bin.apk"
Invoke-Tool (Join-Path $build_tools "apksigner.bat") @("sign", "--ks", $keystore, "--ks-pass", "pass:android", "--key-pass", "pass:android", "--out", (Join-Path $here $apk), $aligned)
Write-Output "== $apk"

if (-not $run) { exit 0 }

# --- run ----------------------------------------------------------------------
# the first adb device that is an emulator ($Emulator) or not
function Get-Device([bool]$Emulator) {
    $lines = @(Invoke-Quiet $adb @("devices"))
    foreach ($line in ($lines | Select-Object -Skip 1)) {
        $cols = @(([string]$line).Trim() -split '\s+')
        if ($cols.Count -lt 2 -or $cols[1] -ne "device") { continue }
        $is_emulator = $cols[0].StartsWith("emulator-")
        if ($is_emulator -eq $Emulator) { return $cols[0] }
    }
    return ""
}
$serial = $env:RF_ANDROID_SERIAL
if (-not $serial -and $kind -eq "sim") {
    $serial = Get-Device $true
    if (-not $serial) {
        $emulator = Join-Path $sdk "emulator\emulator.exe"
        $avd = $env:RF_ANDROID_AVD
        if (-not $avd) {
            $avds = @(Invoke-Quiet $emulator @("-list-avds"))
            if ($avds.Count -gt 0) { $avd = ([string]$avds[0]).Trim() }
        }
        if (-not $avd) {
            Write-Err "build_android: no AVD: make one with avdmanager (docs/platforms/android.md)"
            exit 1
        }
        # (one emulator per AVD: a second one for the same AVD ends at once)
        $emulator_log = Join-Path $here "out\android\emulator.log"
        $emulator_err = Join-Path $here "out\android\emulator.err.log"
        if ($headless) {
            Write-Output "== starting the emulator $avd (no window; stop it with: $adb -s emulator-5584 emu kill)"
            $eargs = @("-avd", $avd, "-no-window", "-no-audio", "-no-boot-anim", "-gpu", "host", "-port", "5584")
            [void](Start-Process -FilePath $emulator -ArgumentList $eargs -WindowStyle Hidden -RedirectStandardOutput $emulator_log -RedirectStandardError $emulator_err)
        } else {
            Write-Output "== starting the emulator $avd in a window (its log: out\android\emulator.log)"
            $eargs = @("-avd", $avd, "-gpu", "host", "-port", "5584")
            [void](Start-Process -FilePath $emulator -ArgumentList $eargs -RedirectStandardOutput $emulator_log -RedirectStandardError $emulator_err)
        }
        $serial = "emulator-5584"
        Invoke-Tool $adb @("-s", $serial, "wait-for-device")
        while ($true) {
            $boot = (@(Invoke-Quiet $adb @("-s", $serial, "shell", "getprop", "sys.boot_completed")) -join "").Trim()
            if ($boot -eq "1") { break }
            Start-Sleep -Seconds 1
        }
    }
} elseif (-not $serial) {
    $serial = Get-Device $false
}
if (-not $serial) {
    Write-Err "build_android: no $kind found (adb devices)"
    exit 1
}
[void](Invoke-Quiet $adb @("-s", $serial, "install", "-r", (Join-Path $here $apk)))
if ($LASTEXITCODE -ne 0) { Write-Err "build_android: adb could not install $apk"; exit 1 }
# the RF_ variables of this shell, for the app: the system property that
# rf-platform reads at start (`NAME=value;...`, at most 91 bytes); what does
# not fit goes into debug.renderfi.env2 ("-" when nothing: no old value stays)
$vars = @(Get-ChildItem Env: | Where-Object { $_.Name -match '^RF_' -and $_.Name -notmatch '^RF_ANDROID_' } | Sort-Object Name | ForEach-Object { $_.Name + "=" + $_.Value })
$app_env = ""
$app_env2 = ""
foreach ($kv in $vars) {
    if (-not $app_env2 -and ($app_env.Length + $kv.Length + 1) -le 91) {
        if ($app_env) { $app_env += ";" }
        $app_env += $kv
    } else {
        if ($app_env2) { $app_env2 += ";" }
        $app_env2 += $kv
    }
}
if (-not $app_env2) { $app_env2 = "-" }
Invoke-Tool $adb @("-s", $serial, "shell", "setprop", "debug.renderfi.env", "'$app_env'")
Invoke-Tool $adb @("-s", $serial, "shell", "setprop", "debug.renderfi.env2", "'$app_env2'")
Invoke-Tool $adb @("-s", $serial, "logcat", "-c")
[void](Invoke-Quiet $adb @("-s", $serial, "shell", "am", "start", "-S", "-n", "$app_id/com.renderfi.RenderfiActivity"))
Write-Output "== $app_id runs on $serial"
if ($log) {
    Start-Sleep -Seconds 1
    $pid_text = (@(Invoke-Quiet $adb @("-s", $serial, "shell", "pidof", $app_id)) -join "").Trim()
    & $adb -s $serial logcat -v brief "--pid=$pid_text"
    exit $LASTEXITCODE
}
exit 0
