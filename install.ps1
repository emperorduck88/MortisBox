$ErrorActionPreference = "Stop"

$Repo = "emperorduck88/MortisBox"
$InstallMode = if ($env:MORTISBOX_MODE) { $env:MORTISBOX_MODE.ToLower() } else { "portable" }

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
} catch {}

function Select-InstallDirectory {
    $desktop = [Environment]::GetFolderPath("Desktop")
    if (-not $desktop) {
        $desktop = Join-Path $env:USERPROFILE "Desktop"
    }

    try {
        Add-Type -AssemblyName System.Windows.Forms
        $owner = New-Object System.Windows.Forms.Form
        $owner.TopMost = $true
        $owner.StartPosition = "CenterScreen"

        $dialog = New-Object System.Windows.Forms.FolderBrowserDialog
        $dialog.Description = "Select installation folder for MortisBox (a 'MortisBox' subfolder will be created inside if needed):"
        $dialog.SelectedPath = $desktop
        $dialog.ShowNewFolderButton = $true

        $result = $dialog.ShowDialog($owner)
        $selected = $dialog.SelectedPath
        $dialog.Dispose()
        $owner.Dispose()

        if ($result -ne [System.Windows.Forms.DialogResult]::OK -or [string]::IsNullOrWhiteSpace($selected)) {
            return $null
        }

        $trimmed = $selected.TrimEnd("\", "/")
        if ((Split-Path -Leaf $trimmed) -ieq "MortisBox") {
            return $trimmed
        }
        return (Join-Path $trimmed "MortisBox")
    } catch {
        return (Join-Path $desktop "MortisBox")
    }
}

if ($InstallMode -ne "installer") {
    if ($env:MORTISBOX_INSTALL_DIR) {
        $InstallDir = $env:MORTISBOX_INSTALL_DIR
    } else {
        Write-Host "Please select the installation folder in the dialog..."
        $InstallDir = Select-InstallDirectory
        if (-not $InstallDir) {
            Write-Host "Installation cancelled."
            return
        }
    }
}

# Resolve latest release tag without hitting GitHub API rate limits
if ($env:MORTISBOX_VERSION) {
    $Tag = "v" + $env:MORTISBOX_VERSION.TrimStart("v")
} else {
    Write-Host "Checking latest MortisBox release..."
    $req = [System.Net.HttpWebRequest]::Create("https://github.com/$Repo/releases/latest")
    $req.AllowAutoRedirect = $false
    $req.UserAgent = "MortisBox-Installer"
    $resp = $req.GetResponse()
    try {
        $location = $resp.Headers["Location"]
    } finally {
        $resp.Close()
    }
    if (-not $location -or $location -notmatch "/tag/([^/]+)$") {
        throw "Failed to resolve latest release tag from GitHub."
    }
    $Tag = $Matches[1]
}

$TagVer = $Tag.TrimStart("v")
$AssetVer = ($TagVer -split "-")[0]

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("mortisbox-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null

try {
    if ($InstallMode -eq "installer") {
        $AssetName = "MortisBox_${AssetVer}_x64-setup.exe"
        $DownloadUrl = "https://github.com/$Repo/releases/download/$Tag/$AssetName"
        $SetupPath = Join-Path $TmpDir $AssetName

        Write-Host "Downloading MortisBox $Tag installer..."
        Invoke-WebRequest -Uri $DownloadUrl -OutFile $SetupPath -UseBasicParsing
        Unblock-File -Path $SetupPath -ErrorAction SilentlyContinue

        Write-Host "Launching installer..."
        Start-Process -FilePath $SetupPath -Wait
        Write-Host "MortisBox $Tag installation finished."
    } else {
        $AssetName = "MortisBox_${AssetVer}_x64-portable.zip"
        $DownloadUrl = "https://github.com/$Repo/releases/download/$Tag/$AssetName"
        $ZipPath = Join-Path $TmpDir $AssetName
        $ExtractDir = Join-Path $TmpDir "extracted"

        Write-Host "Downloading MortisBox $Tag (Windows x64 portable)..."
        Invoke-WebRequest -Uri $DownloadUrl -OutFile $ZipPath -UseBasicParsing
        Unblock-File -Path $ZipPath -ErrorAction SilentlyContinue

        Expand-Archive -Path $ZipPath -DestinationPath $ExtractDir -Force
        $SrcExe = Join-Path $ExtractDir "MortisBox.exe"
        if (-not (Test-Path $SrcExe)) {
            throw "MortisBox.exe not found inside $AssetName."
        }

        # Stop running instance cleanly before replacing the binary (keeps MortisBoxData intact)
        $running = Get-Process -Name "MortisBox" -ErrorAction SilentlyContinue
        if ($running) {
            Write-Host "Closing running MortisBox instance..."
            $running | Stop-Process -Force -ErrorAction SilentlyContinue
            Start-Sleep -Milliseconds 800
        }

        New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
        $DestExe = Join-Path $InstallDir "MortisBox.exe"
        Copy-Item -Path $SrcExe -Destination $DestExe -Force
        Unblock-File -Path $DestExe -ErrorAction SilentlyContinue

        # Create Start Menu & Desktop shortcuts
        $WshShell = New-Object -ComObject WScript.Shell
        $StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
        foreach ($ShortcutDir in @($StartMenuDir, [Environment]::GetFolderPath("Desktop"))) {
            if ($ShortcutDir -and (Test-Path $ShortcutDir)) {
                $Shortcut = $WshShell.CreateShortcut((Join-Path $ShortcutDir "MortisBox.lnk"))
                $Shortcut.TargetPath = $DestExe
                $Shortcut.WorkingDirectory = $InstallDir
                $Shortcut.IconLocation = "$DestExe,0"
                $Shortcut.Save()
            }
        }

        Write-Host ""
        Write-Host "MortisBox $Tag installed to: $DestExe"
        Write-Host "Data folder will be stored next to the executable ($InstallDir\MortisBoxData)."
        Write-Host "Shortcuts have been added to Desktop and Start Menu."
    }
} finally {
    Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
