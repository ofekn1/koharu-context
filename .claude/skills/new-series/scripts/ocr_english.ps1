# Reads the English in lettered page images with Windows' own OCR, into one text file.
#
#   powershell -ExecutionPolicy Bypass -File ocr_english.ps1 -Root "<folder>" -Out "<file.txt>"
#
# Root holds one folder of images per chapter. Each chapter starts with a line "=== <folder>",
# then one line per page: "<image name>: <text>". Needs Windows PowerShell 5.1 (`powershell`, not
# `pwsh`), which can call Windows' OCR.
param([Parameter(Mandatory)][string]$Root, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
$null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics, ContentType = WindowsRuntime]
$null = [Windows.Globalization.Language, Windows.Globalization, ContentType = WindowsRuntime]
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and
    $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
function Await($operation, [Type]$type) {
  $task = $asTask.MakeGenericMethod($type).Invoke($null, @($operation))
  $task.Wait()
  $task.Result
}
$engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage([Windows.Globalization.Language]::new('en-US'))
if ($null -eq $engine) { throw "Windows has no English OCR: add English in Settings, Time & language" }
$most = [Windows.Media.Ocr.OcrEngine]::MaxImageDimension
$text = New-Object System.Text.StringBuilder
foreach ($chapter in Get-ChildItem -LiteralPath $Root -Directory | Sort-Object Name) {
  [void]$text.AppendLine("=== $($chapter.Name)")
  $images = Get-ChildItem -LiteralPath $chapter.FullName -File |
    Where-Object Extension -match '^\.(png|jpe?g|webp)$' | Sort-Object Name
  foreach ($image in $images) {
    $file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($image.FullName)) ([Windows.Storage.StorageFile])
    $stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
    try {
      $decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
      $transform = New-Object Windows.Graphics.Imaging.BitmapTransform
      $longest = [Math]::Max($decoder.PixelHeight, $decoder.PixelWidth)
      if ($longest -gt $most) {
        $transform.ScaledHeight = [uint32][Math]::Floor($decoder.PixelHeight * $most / $longest)
        $transform.ScaledWidth = [uint32][Math]::Floor($decoder.PixelWidth * $most / $longest)
      }
      $bitmap = Await ($decoder.GetSoftwareBitmapAsync(
          [Windows.Graphics.Imaging.BitmapPixelFormat]::Bgra8,
          [Windows.Graphics.Imaging.BitmapAlphaMode]::Premultiplied, $transform,
          [Windows.Graphics.Imaging.ExifOrientationMode]::IgnoreExifOrientation,
          [Windows.Graphics.Imaging.ColorManagementMode]::DoNotColorManage)) ([Windows.Graphics.Imaging.SoftwareBitmap])
      $read = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
      $line = ($read.Lines | ForEach-Object Text) -join ' '
      if ($line) { [void]$text.AppendLine("$($image.BaseName): $line") }
    } finally {
      $stream.Dispose()
    }
  }
  Write-Output "$($chapter.Name): $(@($images).Count) pages"
}
[System.IO.File]::WriteAllText($Out, $text.ToString(), (New-Object System.Text.UTF8Encoding $false))
