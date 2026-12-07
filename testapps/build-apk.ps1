# Builds a test APK from testapps/<name> with the local Android SDK (aapt2 + javac + d8).
# Usage: powershell -File testapps/build-apk.ps1 counter
param([string]$Name = "counter")
$ErrorActionPreference = "Stop"

$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { Join-Path $env:LOCALAPPDATA "Android\Sdk" }
$bt = Get-ChildItem (Join-Path $sdk "build-tools") | Sort-Object Name -Descending | Select-Object -First 1 -ExpandProperty FullName
$jar = Get-ChildItem (Join-Path $sdk "platforms") -Filter "android-3*" | Where-Object { Test-Path (Join-Path $_.FullName "android.jar") } |
    Sort-Object Name -Descending | Select-Object -First 1 | ForEach-Object { Join-Path $_.FullName "android.jar" }
$jbr = "C:\Program Files\Android\Android Studio\jbr"
if (Test-Path $jbr) { $env:JAVA_HOME = $jbr; $env:PATH = "$jbr\bin;$env:PATH" }

$root = Join-Path $PSScriptRoot $Name
$out = Join-Path $PSScriptRoot "out\$Name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force "$out\gen", "$out\classes", "$out\dex" | Out-Null

$icon = Join-Path $root "res\drawable\ic_launcher.png"
if (-not (Test-Path $icon)) {
    Add-Type -AssemblyName System.Drawing
    New-Item -ItemType Directory -Force (Split-Path $icon) | Out-Null
    $bmp = New-Object System.Drawing.Bitmap 96, 96
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = "AntiAlias"
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.FillEllipse((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 63, 81, 181))), 4, 4, 88, 88)
    $font = New-Object System.Drawing.Font "Segoe UI", 34, ([System.Drawing.FontStyle]::Bold)
    $fmt = New-Object System.Drawing.StringFormat
    $fmt.Alignment = "Center"; $fmt.LineAlignment = "Center"
    $g.DrawString("N", $font, [System.Drawing.Brushes]::White, (New-Object System.Drawing.RectangleF 0, 0, 96, 96), $fmt)
    $bmp.Save($icon, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
}

& "$bt\aapt2.exe" compile --dir "$root\res" -o "$out\res.zip"
if ($LASTEXITCODE) { throw "aapt2 compile failed" }
& "$bt\aapt2.exe" link -o "$out\base.apk" -I $jar --manifest "$root\AndroidManifest.xml" --java "$out\gen" `
    --min-sdk-version 24 --target-sdk-version 34 "$out\res.zip"
if ($LASTEXITCODE) { throw "aapt2 link failed" }

$sources = @(Get-ChildItem -Recurse "$root\src", "$out\gen" -Filter *.java | ForEach-Object FullName)
& javac -nowarn -Xlint:-options --release 8 -classpath $jar -d "$out\classes" @sources
if ($LASTEXITCODE) { throw "javac failed" }

$classes = @(Get-ChildItem -Recurse "$out\classes" -Filter *.class | ForEach-Object FullName)
& "$bt\d8.bat" --min-api 24 --lib $jar --output "$out\dex" @classes
if ($LASTEXITCODE) { throw "d8 failed" }

Add-Type -AssemblyName System.IO.Compression.FileSystem
$apk = Join-Path $PSScriptRoot "out\$Name.apk"
Copy-Item "$out\base.apk" $apk -Force
$zip = [System.IO.Compression.ZipFile]::Open($apk, "Update")
Get-ChildItem "$out\dex" -Filter *.dex | ForEach-Object {
    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $_.FullName, $_.Name) | Out-Null
}
$zip.Dispose()
Write-Host "built $apk ($((Get-Item $apk).Length) bytes)"
