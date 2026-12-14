# Verify the icon Windows extracts from the actual installed executable,
# independently of Tauri's window image and the Explorer icon cache.
param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][string]$IconFile
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class UncopyIconExtraction {
    [DllImport("shell32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    public static extern uint ExtractIconExW(string file, int index,
        [Out] IntPtr[] large, [Out] IntPtr[] small, uint count);
    [DllImport("user32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DestroyIcon(IntPtr icon);
}
'@

function Get-IconPixels([IntPtr]$Handle) {
    $icon = [System.Drawing.Icon]::FromHandle($Handle)
    try {
        $bitmap = $icon.ToBitmap()
        try {
            $pixels = [System.Text.StringBuilder]::new()
            for ($y = 0; $y -lt $bitmap.Height; $y++) {
                for ($x = 0; $x -lt $bitmap.Width; $x++) {
                    $color = $bitmap.GetPixel($x, $y)
                    # Invisible RGB may differ without affecting the icon.
                    if ($color.A -eq 0) { [void]$pixels.Append('00000000') }
                    else { [void]$pixels.Append($color.ToArgb().ToString('X8')) }
                }
            }
            $data = [System.Text.Encoding]::ASCII.GetBytes($pixels.ToString())
            $hash = [Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($data))
            return "$($bitmap.Width)x$($bitmap.Height):$hash"
        } finally { $bitmap.Dispose() }
    } finally { $icon.Dispose() }
}

function Get-ShellIcons([string]$Path) {
    $absolute = (Resolve-Path -LiteralPath $Path).Path
    $large = [IntPtr[]]::new(1)
    $small = [IntPtr[]]::new(1)
    try {
        $count = [UncopyIconExtraction]::ExtractIconExW($absolute, 0, $large, $small, 1)
        if ($count -eq 0 -or $count -eq [uint32]::MaxValue -or
            $large[0] -eq [IntPtr]::Zero -or $small[0] -eq [IntPtr]::Zero) {
            throw "Could not extract both primary shell icons from $absolute"
        }
        return @{
            Large = Get-IconPixels $large[0]
            Small = Get-IconPixels $small[0]
        }
    } finally {
        foreach ($handle in @($large[0], $small[0])) {
            if ($handle -ne [IntPtr]::Zero) {
                [void][UncopyIconExtraction]::DestroyIcon($handle)
            }
        }
    }
}

$expected = Get-ShellIcons $IconFile
$actual = Get-ShellIcons $Executable
foreach ($size in @('Small', 'Large')) {
    Write-Host "${size} icon: expected $($expected[$size]); installed $($actual[$size])"
    if ($expected[$size] -ne $actual[$size]) {
        throw "Installed executable's $size shell icon differs from the intended ICO."
    }
}
Write-Host 'Installed executable shell icons match the intended source icon.'
