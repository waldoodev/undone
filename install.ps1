# Installs Undone on Windows: takes the program from the project's releases,
# checks it against the published checksum, puts it into
# %LOCALAPPDATA%\Programs\Undone and adds that folder to your PATH.
# Run it again later and it puts the newest version over the old one, also
# while Undone is in use.
#
#   irm https://raw.githubusercontent.com/waldoodev/undone/main/install.ps1 | iex
#
# What can be set (all optional, as environment variables):
#   UNDONE_VERSION   the version to install, like v0.1.0 (default: the latest)
#   UNDONE_BIN       the folder for the program
#   UNDONE_NO_PATH   1 leaves your PATH alone
#   UNDONE_FROM      a folder or a web address that already holds the
#                    download and SHA256SUMS.txt (a copy you made, a mirror)
#   UNDONE_REPO      another copy of the project on GitHub, as owner/name

# In a block of its own, so nothing set here stays behind in your terminal.
& {
    $ErrorActionPreference = "Stop"
    # The progress bar of Windows PowerShell 5 makes a download many times slower.
    $ProgressPreference = "SilentlyContinue"
    $repo = if ($env:UNDONE_REPO) { $env:UNDONE_REPO } else { "waldoodev/undone" }
    $bin = if ($env:UNDONE_BIN) { $env:UNDONE_BIN } else { Join-Path $env:LOCALAPPDATA "Programs\Undone" }
    # The one Windows download. It also runs on Windows for ARM.
    $name = "undone-x86_64-pc-windows-msvc"

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("undone-install-" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force $tmp | Out-Null
    try {
        $from = $env:UNDONE_FROM
        if ($from -and $from -notmatch "^https?://") {
            foreach ($file in "$name.zip", "SHA256SUMS.txt") {
                if (-not (Test-Path -LiteralPath (Join-Path $from $file))) { throw "there is no $file in $from" }
                Copy-Item -LiteralPath (Join-Path $from $file) $tmp
            }
        }
        else {
            if (-not $from) {
                # No question to GitHub's API (it turns shared addresses away
                # after a few dozen an hour): the newest release has an
                # address of its own.
                $from = if ($env:UNDONE_VERSION) { "https://github.com/$repo/releases/download/$($env:UNDONE_VERSION)" }
                else { "https://github.com/$repo/releases/latest/download" }
            }
            $from = $from.TrimEnd("/")
            # Windows PowerShell 5 does not offer TLS 1.2 by itself.
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            Write-Host "Downloading Undone..."
            foreach ($file in "$name.zip", "SHA256SUMS.txt") {
                try { Invoke-WebRequest "$from/$file" -OutFile (Join-Path $tmp $file) -UseBasicParsing }
                catch { throw "cannot download $from/$file ($($_.Exception.Message))" }
            }
        }

        # The download must be the very file the project published.
        $zip = Join-Path $tmp "$name.zip"
        $want = $null
        foreach ($line in Get-Content -LiteralPath (Join-Path $tmp "SHA256SUMS.txt")) {
            $parts = $line.Trim() -split "\s+", 2
            if ($parts.Count -eq 2 -and $parts[1].TrimStart("*") -eq "$name.zip") { $want = $parts[0] }
        }
        if (-not $want) { throw "SHA256SUMS.txt does not list $name.zip" }
        $have = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
        if ($want -ne $have) { throw "the download does not match its checksum. Nothing was installed" }

        Expand-Archive -LiteralPath $zip -DestinationPath $tmp -Force
        $program = Join-Path $tmp "$name\undone.exe"
        if (-not (Test-Path -LiteralPath $program)) { throw "the download has no program in it" }
        # It must start on this computer before it replaces anything.
        $version = $null
        try { $version = & $program --version } catch { }
        if (-not $version) { throw "the downloaded program does not start on this computer. Nothing was installed" }

        New-Item -ItemType Directory -Force $bin | Out-Null
        $bin = (Resolve-Path -LiteralPath $bin).ProviderPath
        $dest = Join-Path $bin "undone.exe"
        # Old copies an earlier update moved aside, that nobody runs any more.
        Get-ChildItem -LiteralPath $bin -Filter "undone.old-*" -ErrorAction SilentlyContinue |
            Remove-Item -Force -ErrorAction SilentlyContinue
        $same = (Test-Path -LiteralPath $dest) -and
            ((Get-FileHash -LiteralPath $dest -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $program -Algorithm SHA256).Hash)
        if ($same) {
            Write-Host "This version is installed already ($version): $dest"
        }
        else {
            # A copy that is in use (its watcher runs in the background, an
            # agent holds its tools open) cannot be overwritten on Windows,
            # only renamed. So it is moved aside; its watcher sees the new
            # program and hands over to it within seconds.
            $aside = $null
            if (Test-Path -LiteralPath $dest) {
                $aside = Join-Path $bin ("undone.old-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
                Move-Item -LiteralPath $dest $aside -Force
            }
            try { Copy-Item -LiteralPath $program $dest -Force }
            catch {
                if ($aside) { Move-Item -LiteralPath $aside $dest -Force }
                throw
            }
            if ($aside) { Remove-Item -LiteralPath $aside -Force -ErrorAction SilentlyContinue }
            Write-Host "Undone is installed ($version): $dest"
        }

        if ($env:UNDONE_NO_PATH -eq "1") {
            Write-Host "Your PATH was left alone. To run it from anywhere, add this folder to it: $bin"
        }
        else {
            $mine = [Environment]::GetEnvironmentVariable("Path", "User")
            $folders = @($mine -split ";" | Where-Object { $_ })
            if (@($folders | Where-Object { $_.TrimEnd("\") -eq $bin.TrimEnd("\") }).Count -eq 0) {
                [Environment]::SetEnvironmentVariable("Path", (($folders + $bin) -join ";"), "User")
                Write-Host "Added $bin to your PATH."
            }
            # This terminal too, so `undone` works without opening a new one.
            if (@($env:Path -split ";" | Where-Object { $_.TrimEnd("\") -eq $bin.TrimEnd("\") }).Count -eq 0) {
                $env:Path = "$($env:Path.TrimEnd(';'));$bin"
            }
        }
        Write-Host ""
        Write-Host "Now go to your project folder and type:  undone"
    }
    finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
