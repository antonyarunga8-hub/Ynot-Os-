# Makes a JPEG copy of a PNG file, for presentation. Windows only, because it
# uses the encoder of System.Drawing. The PNG file stays the evidence.
#
#     powershell -File tools/jpeg.ps1 SOURCE.png TARGET.jpg [QUALITY]
param([Parameter(Mandatory)][string]$Source, [Parameter(Mandatory)][string]$Target, [int]$Quality = 95)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$full = { param($path) $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($path) }
$image = [Drawing.Image]::FromFile((& $full $Source))
try {
    # JPEG has no transparency, so it gets a white background.
    $solid = New-Object Drawing.Bitmap $image.Width, $image.Height, ([Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $canvas = [Drawing.Graphics]::FromImage($solid)
    $canvas.Clear([Drawing.Color]::White)
    $canvas.DrawImage($image, 0, 0, $image.Width, $image.Height)
    $codec = [Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
    $options = New-Object Drawing.Imaging.EncoderParameters 1
    $options.Param[0] = New-Object Drawing.Imaging.EncoderParameter ([Drawing.Imaging.Encoder]::Quality), ([long]$Quality)
    $solid.Save((& $full $Target), $codec, $options)
} finally {
    $image.Dispose()
}
