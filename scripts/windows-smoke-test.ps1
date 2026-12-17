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
        # WebView2 can still be starting when the process first enters its message loop.
        # Wait for a visible, responsive app window, with a fixed upper bound on cold starts.
        $deadline = [System.Diagnostics.Stopwatch]::StartNew()
        do {
            if ($app.WaitForExit(1000)) { throw "GlideSend exited with code $($app.ExitCode)" }
            $app.Refresh()
            $ready = $app.MainWindowHandle -ne 0 -and $app.MainWindowTitle -eq 'GlideSend' -and $app.Responding
        } until ($ready -or $deadline.Elapsed.TotalSeconds -ge 60)
        if (-not $ready) {
            throw "No responsive GlideSend window in 60s. Title '$($app.MainWindowTitle)', handle $($app.MainWindowHandle)"
        }
        if ($app.WaitForExit(3000)) { throw "GlideSend closed unexpectedly with code $($app.ExitCode)" }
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
