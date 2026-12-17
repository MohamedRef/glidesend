# Exercise the same ZIP users download, including its WebView2 loader and resources.
$ErrorActionPreference = 'Stop'
$packages = @(Get-ChildItem -Path 'dist/windows/*.zip')
if ($packages.Count -ne 1) { throw 'Expected one Windows ZIP' }
$stage = Join-Path ([System.IO.Path]::GetTempPath()) ("GlideSend QA " + [guid]::NewGuid())
try {
    Expand-Archive -LiteralPath $packages[0].FullName -DestinationPath $stage
    $exe = Join-Path $stage $packages[0].BaseName 'glidesend-app.exe'
    $app = Start-Process -FilePath $exe -WorkingDirectory (Split-Path $exe) -PassThru
    try {
        if (-not $app.WaitForInputIdle(60000)) { throw 'GlideSend did not become responsive' }
        if ($app.WaitForExit(5000)) { throw "GlideSend exited with code $($app.ExitCode)" }
        $app.Refresh()
        if ($app.MainWindowHandle -eq 0 -or $app.MainWindowTitle -ne 'GlideSend' -or -not $app.Responding) {
            throw "Expected a responsive GlideSend window, saw '$($app.MainWindowTitle)'"
        }
        Write-Output "Opened $($app.MainWindowTitle) from $($packages[0].Name)"
    } finally {
        if (-not $app.HasExited) {
            $null = $app.CloseMainWindow()
            if (-not $app.WaitForExit(5000)) { $app.Kill() }
        }
        $app.Dispose()
    }
} finally {
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
}
