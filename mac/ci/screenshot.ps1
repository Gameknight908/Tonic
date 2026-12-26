# SPDX-License-Identifier: GPL-3.0-or-later
# Prints a small picture of the runner's screen as base64, so it can be read
# from the job log.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$screen = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
[System.Drawing.Graphics]::FromImage($screen).CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
$small = New-Object System.Drawing.Bitmap $screen, 960, ([int](960 * $bounds.Height / $bounds.Width))
$bytes = New-Object System.IO.MemoryStream
$small.Save($bytes, [System.Drawing.Imaging.ImageFormat]::Jpeg)
$text = [Convert]::ToBase64String($bytes.ToArray())
for ($at = 0; $at -lt $text.Length; $at += 2000) { "SHOT:" + $text.Substring($at, [Math]::Min(2000, $text.Length - $at)) }
