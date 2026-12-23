@echo off
rem ===========================================================================
rem  ODIS'i eski haline getir  (Uzak Tuner kok XML geri yukleme)
rem
rem  D-PDU API kok dosyalarindaki (registry "Root File" degerleri)
rem  Uzak Tuner degisikliklerini BIREBIR geri alir:
rem    - "REMOTE_UDS_BACKUP_BEGIN ... END" yorumundaki orijinal VW bloklarini acar
rem    - "uzak-tuner:remote" isaretli eklenen bloklari siler
rem    - dosya zaten temizse HICBIR SEYE DOKUNMAZ
rem
rem  Yonetici hakki gerekir (kendisi UAC ister).
rem ===========================================================================
setlocal
net session >nul 2>&1
if errorlevel 1 (
  echo [BILGI] Bu betik yonetici hakki ister. Yeniden baslatiliyor...
  powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
  exit /b
)
powershell -NoProfile -ExecutionPolicy Bypass -Command "$t=[IO.File]::ReadAllText('%~f0'); $m='#' + '---PS---'; $i=$t.LastIndexOf($m); iex $t.Substring($i + 9)"
echo.
pause
exit /b
#---PS---
$ErrorActionPreference = 'Stop'
$BEG   = 'REMOTE_UDS_BACKUP_BEGIN:'
$BEND  = 'REMOTE_UDS_BACKUP_END:'
$MARK  = 'uzak-tuner:remote'
$DIRTY = @('REMOTE_UDS', 'PDUAPI_Remote', 'uzak-tuner')

function Show-Providers([string]$text) {
    $rx = [regex]'(?s)<MVCI_PDU_API\b[^>]*>.*?</MVCI_PDU_API>'
    foreach ($m in $rx.Matches($text)) {
        $b = $m.Value
        $sn = ''
        $lib = ''
        $s = [regex]::Match($b, '(?s)<SHORT_NAME>(.*?)</SHORT_NAME>')
        if ($s.Success) { $sn = $s.Groups[1].Value.Trim() }
        $l = [regex]::Match($b, '(?s)<LIBRARY_FILE>([^<]*)</LIBRARY_FILE>')
        if ($l.Success) { $lib = $l.Groups[1].Value.Trim() }
        if (-not $l.Success) {
            $l2 = [regex]::Match($b, '(?s)<LIBRARY_FILE\b[^>]*URI="([^"]*)"')
            if ($l2.Success) { $lib = $l2.Groups[1].Value.Trim() }
        }
        Write-Host ("  {0,-28} {1}" -f $sn, $lib)
    }
}

function Invoke-Restore([string]$xml) {
    $out = $xml
    $count = 0

    # 1) Yorumlanmis orijinal bloklari geri ac
    while ($true) {
        $bi = $out.IndexOf($BEG)
        if ($bi -lt 0) { break }
        $c = $out.LastIndexOf('<!--', $bi)
        if ($c -lt 0) { break }
        $ls = $out.LastIndexOf("`n", [Math]::Max(0, $c - 1))
        if ($ls -lt 0) { $ls = 0 } else { $ls = $ls + 1 }
        $cs = $c
        if ($ls -le $c -and $out.Substring($ls, $c - $ls).Trim() -eq '') { $cs = $ls }
        $ei = $out.IndexOf($BEND, $bi)
        if ($ei -lt 0) { break }
        $cl = $out.IndexOf('-->', $ei)
        if ($cl -lt 0) { break }
        $ce = $cl + 3
        $inner = $out.Substring($cs, $ce - $cs)
        $nl = $inner.IndexOf("`n")
        if ($nl -lt 0) { break }
        $endIdx = $inner.IndexOf($BEND)
        if ($endIdx -lt 0) { break }
        $e = $inner.Substring(0, $endIdx).TrimEnd().Length
        $body = $inner.Substring($nl + 1, $e - ($nl + 1))
        if (-not $body.EndsWith("`n")) { $body = $body + "`n" }
        $after = $ce
        if ($out.Substring($after).StartsWith("`r`n")) { $after += 2 }
        elseif ($out.Substring($after).StartsWith("`n")) { $after += 1 }
        $out = $out.Substring(0, $cs) + $body + $out.Substring($after)
        $count++
    }

    # 2) Bizim bloklarimizi kaldir (yorum kendi <!-- adresinden silinir, satir basindan degil)
    $guard = 0
    while ($guard -lt 64) {
        $guard++
        $mp = $out.IndexOf($MARK)
        if ($mp -lt 0) { break }
        $b = $out.LastIndexOf('<!--', $mp)
        if ($b -lt 0) { $b = $mp }
        $rc = $out.IndexOf('-->', $mp)
        if ($rc -lt 0) { break }
        $be = $rc + 3

        $end = $be
        $j = $be
        while ($j -lt $out.Length -and [char]::IsWhiteSpace($out[$j])) { $j++ }
        if ($j -lt $out.Length -and $out.Substring($j).StartsWith('<MVCI_PDU_API')) {
            $bend = $out.IndexOf('</MVCI_PDU_API>', $j)
            if ($bend -lt 0) { break }
            $end = $bend + 15
            $c2 = $out.IndexOf('<!--', $end)
            if ($c2 -ge 0 -and ($c2 - $end -lt 24) -and ($out.Substring($end, $c2 - $end).Trim() -eq '')) {
                $ce2 = $out.IndexOf('-->', $c2)
                if ($ce2 -ge 0) {
                    $cand = $out.Substring($c2, $ce2 - $c2)
                    if ($cand.Contains($MARK) -and $cand.Contains('end')) { $end = $ce2 + 3 }
                }
            }
        }
        $ls2 = $out.LastIndexOf("`n", [Math]::Max(0, $b - 1))
        if ($ls2 -lt 0) { $ls2 = 0 } else { $ls2 = $ls2 + 1 }
        $start = $b
        if ($out.Substring($ls2, $b - $ls2).Trim() -eq '') { $start = $ls2 }
        if ($out.Substring($end).StartsWith("`r`n")) { $end += 2 }
        elseif ($out.Substring($end).StartsWith("`n")) { $end += 1 }
        if ($end -le $start) { break }
        $out = $out.Substring(0, $start) + $out.Substring($end)
    }

    # 3) Artik bosluk (> ile < arasi yalniz bosluk) satir sonuna indir
    $sb = New-Object System.Text.StringBuilder
    $i = 0
    while ($i -lt $out.Length) {
        if ($out[$i] -eq '>') {
            $j2 = $i + 1
            while ($j2 -lt $out.Length -and ($out[$j2] -eq ' ' -or $out[$j2] -eq "`t")) { $j2++ }
            if ($j2 -gt $i + 1 -and $j2 -lt $out.Length -and $out[$j2] -eq '<') {
                [void]$sb.Append(">`n")
                $i = $j2
                continue
            }
        }
        [void]$sb.Append($out[$i])
        $i++
    }
    return @{ Text = $sb.ToString(); Count = $count }
}

function Get-RegRootFile([string]$view) {
    $k = 'HKLM:\SOFTWARE\D-PDU API'
    if ($view -eq 'x86') { $k = 'HKLM:\SOFTWARE\WOW6432Node\D-PDU API' }
    try { return (Get-ItemProperty -Path $k -Name 'Root File' -ErrorAction Stop).'Root File' } catch { return $null }
}

function Convert-ToPath([string]$v) {
    $v = $v.Trim()
    if ($v -match '^(?i)file:') {
        $body = $v.Substring(5)
        if ($body.StartsWith('//') -and -not $body.StartsWith('///')) {
            return ('\\' + $body.Substring(2).Replace('/', '\'))
        }
        return $body.TrimStart('/').Replace('/', '\')
    }
    return $v
}

Write-Host ''
Write-Host '  === ODIS / D-PDU kok XML geri yukleme ===' -ForegroundColor Cyan
Write-Host ''

$targets = New-Object System.Collections.ArrayList
foreach ($view in @('x64', 'x86')) {
    $rf = Get-RegRootFile $view
    if (-not $rf) {
        Write-Host ("registry {0}: Root File yok -> atlandi" -f $view)
        continue
    }
    $p = Convert-ToPath $rf
    Write-Host ("registry {0}: Root File = {1}" -f $view, $p)
    if (-not $targets.Contains($p)) { [void]$targets.Add($p) }
}

if ($targets.Count -eq 0) {
    Write-Host '[UYARI] Registry Root File degeri yok; yapilacak islem yok.'
    exit 0
}

foreach ($path in $targets) {
    if (-not (Test-Path -LiteralPath $path)) {
        Write-Host ("{0} -> yok, atlandi" -f $path)
        continue
    }
    $bytes = [IO.File]::ReadAllBytes($path)
    $bom = ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF)
    $text = [Text.Encoding]::UTF8.GetString($bytes)
    if ($bom) { $text = $text.Substring(1) }

    $hasMarkers = $text.Contains($BEG) -or $text.Contains($MARK)
    if ($hasMarkers) {
        $r = Invoke-Restore $text
        if ($r.Text -ne $text) {
            [IO.File]::WriteAllText($path, $r.Text, (New-Object System.Text.UTF8Encoding($bom)))
            Write-Host ("{0} -> {1} alias geri yazildi" -f $path, $r.Count) -ForegroundColor Green
        } else {
            Write-Host ("{0} -> degisiklik yok (zaten temiz)" -f $path) -ForegroundColor Green
        }
    } else {
        $dirty = $false
        foreach ($d in $DIRTY) { if ($text.Contains($d)) { $dirty = $true } }
        if ($dirty) {
            Write-Host ("{0} -> DIKKAT: Uzak Tuner izi var ama isaretci yok." -f $path) -ForegroundColor Yellow
        } else {
            Write-Host ("{0} -> degisiklik yok (zaten temiz)" -f $path) -ForegroundColor Green
        }
    }
}

Write-Host ''
Write-Host '  --- Kok dosyalardaki saglayicilar ---'
foreach ($path in $targets) {
    if (Test-Path -LiteralPath $path) {
        $txt = [IO.File]::ReadAllText($path)
        Write-Host ("{0}" -f $path)
        Show-Providers $txt
    }
}
Write-Host ''
Write-Host '  Kontrol: VW_D_PDU_API_OS/OE -> PDUAPI_VW.dll gorunmeli;'
Write-Host '  REMOTE_UDS veya PDUAPI_Remote satiri OLMAMALI.'
Write-Host '  ODIS/VCTool u kapatip yeniden baslatmak yeterlidir.'
