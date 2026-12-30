# SessionStart hook fallback for Windows PowerShell. Injects the full
# marshal ruleset when the user has opted in by creating
# $CLAUDE_CONFIG_DIR/.marshal-always (default ~/.claude).
# When CLAUDE_CODE_SUBPROCESS_ENV_SCRUB=1 strips CLAUDE_CONFIG_DIR, checks the
# parent of \plugins\cache\ before falling back to ~/.claude. Codex looks in
# $CODEX_HOME (default ~/.codex) first.
# Never blocks session start: any failure exits 0.

# Port of classifyModeMessage in mode-phrases.mjs: $true when the message turns
# ADHD mode off, $false when it turns it on, $null when it does neither. Keep this
# file ASCII: Windows PowerShell reads it in the ANSI code page.
function Get-ModeSwitch([string]$text) {
  $phrase = '(?:stop adhd mode|normal mode|turn off adhd mode|adhd mode off)'
  $prefix = '(?:(?:please|ok|okay)[,.!]? )*'
  $suffix = '(?:[,.!]? (?:please|now|thanks))*'

  $message = $text.ToLowerInvariant() -replace '[\u2018-\u201B]', "'" -replace '[\u201C-\u201F]', '"'
  $message = ($message -replace '\s*[\r\n]\s*', "`n" -replace '[^\S\n]+', ' ').Trim()

  if ($message -cmatch '^<command-' -and $message -cmatch '<command-name>/(?:marshal:)?marshal</command-name>') {
    return $message -cmatch '<command-args>\s*(?:off|stop)\s*</command-args>'
  }
  if ($message -cmatch '^(?:/(?:marshal:|skill:)?|\$)marshal(?![\w:/.-])\s*([\s\S]*)$') {
    return $Matches[1] -cmatch '^(?:off|stop)$'
  }

  $bare = $message -replace "`n", ' ' -replace '^["''` ]+', '' -replace '["''`.!,;: ]+$', ''
  if ($bare -cmatch "^$prefix$phrase$suffix`$") { return $true }
  if ($bare -cmatch "^$prefix(?:adhd mode on|turn on adhd mode|start adhd mode)$suffix`$") { return $false }
  if ($message -cmatch "^$prefix$phrase$suffix(?:[.,;:!]|\n| (?:and|then)\b| [-\u2013\u2014] )(?=[\s\S]*[\p{L}\p{N}])") { return $true }
  return $null
}

# The host may leave stdin open, so stop at the first complete JSON value, at
# 1 MiB, or after two seconds.
function Read-Payload {
  if (-not [Console]::IsInputRedirected) { return $null }
  $stdin = [Console]::OpenStandardInput()
  $buffer = New-Object byte[] 65536
  $received = New-Object System.IO.MemoryStream
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  while ($received.Length -lt 1MB) {
    $left = [Math]::Max(0, 2000 - [int]$clock.ElapsedMilliseconds)
    $read = $stdin.ReadAsync($buffer, 0, $buffer.Length)
    if (-not $read.Wait($left) -or $read.Result -eq 0) { break }
    $received.Write($buffer, 0, $read.Result)
    try {
      $json = [System.Text.Encoding]::UTF8.GetString($received.ToArray()).TrimStart([char]0xFEFF)
      return ConvertFrom-Json $json
    } catch {
      # Not complete yet.
    }
  }
  return $null
}

# Whether the user's latest mode switch in the transcript turned ADHD mode off.
# Reads the same record shapes and the same 16 MiB window as always-on.mjs.
function Test-StoppedInTranscript($payload) {
  if (-not $payload -or @('compact', 'resume') -cnotcontains $payload.source) { return $false }
  if (-not $payload.transcript_path) { return $false }
  $stopped = $false
  $share = [System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete
  $stream = New-Object System.IO.FileStream $payload.transcript_path, ([System.IO.FileMode]::Open), ([System.IO.FileAccess]::Read), $share
  try {
    $partial = $stream.Length -gt 16MB
    if ($partial) { [void]$stream.Seek(-16MB, [System.IO.SeekOrigin]::End) }
    $reader = New-Object System.IO.StreamReader $stream, ([System.Text.Encoding]::UTF8)
    if ($partial) { [void]$reader.ReadLine() }
    while ($null -ne ($line = $reader.ReadLine())) {
      if ($line -notmatch 'adhd|normal|marshal') { continue }
      try { $record = ConvertFrom-Json $line } catch { continue }
      if ($record.isMeta -or $record.isCompactSummary -or $record.isSidechain) { continue }
      $source = $record
      foreach ($key in 'attachment', 'payload', 'message') {
        if ($null -ne $record.$key) { $source = $record.$key; break }
      }
      if ($record.type -cne 'user' -and $source.role -cne 'user' -and
        @('user_message', 'queued_command') -cnotcontains $source.type) { continue }
      $content = $null
      foreach ($key in 'content', 'prompt', 'message', 'text') {
        if ($null -ne $source.$key) { $content = $source.$key; break }
      }
      foreach ($part in @($content)) {
        $text = $null
        if ($part -is [string]) { $text = $part }
        elseif (@('text', 'input_text') -ccontains $part.type) { $text = $part.text }
        if ($text -isnot [string]) { continue }
        $switch = Get-ModeSwitch $text
        if ($null -ne $switch) { $stopped = $switch }
      }
    }
  } finally {
    $stream.Dispose()
  }
  return $stopped
}

try {
  $scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
  $profileDir = [Environment]::GetFolderPath("UserProfile")
  $codexFlag = if ($env:CODEX_HOME) {
    Join-Path $env:CODEX_HOME ".marshal-always"
  } elseif ($scriptDir -match '[\\/]\.codex[\\/]') {
    Join-Path (Join-Path $profileDir ".codex") ".marshal-always"
  }

  if ($env:QODER_PLUGIN_ROOT) {
    $dir = if ($env:QODER_CONFIG_DIR) { $env:QODER_CONFIG_DIR } else { Join-Path $HOME ".qoder" }
    $flagPath = Join-Path $dir ".marshal-always"
  } elseif ($codexFlag -and (Test-Path -LiteralPath $codexFlag -PathType Leaf)) {
    $flagPath = $codexFlag
  } elseif ($env:CLAUDE_CONFIG_DIR) {
    $flagPath = Join-Path $env:CLAUDE_CONFIG_DIR ".marshal-always"
  } else {
    $flagPath = Join-Path (Join-Path $profileDir ".claude") ".marshal-always"
    if (-not $env:PLUGIN_ROOT -or $env:CLAUDE_PLUGIN_ROOT) {
      $sep = [System.IO.Path]::DirectorySeparatorChar
      $marker = "${sep}plugins${sep}cache${sep}"
      $index = $scriptDir.IndexOf($marker, [System.StringComparison]::OrdinalIgnoreCase)
      if ($index -gt 0) {
        $cacheFlag = Join-Path $scriptDir.Substring(0, $index) ".marshal-always"
        if (Test-Path -LiteralPath $cacheFlag -PathType Leaf) {
          $flagPath = $cacheFlag
        }
      }
    }
  }

  if (-not (Test-Path -LiteralPath $flagPath -PathType Leaf)) {
    exit 0
  }

  $skillPath = Join-Path $scriptDir "../skills/marshal/SKILL.md"
  if (-not (Test-Path -LiteralPath $skillPath -PathType Leaf)) {
    exit 0
  }

  $stopped = $false
  try {
    $stopped = Test-StoppedInTranscript (Read-Payload)
  } catch {
    # An unreadable transcript says nothing about the mode.
  }
  if ($stopped) { exit 0 }

  $lines = [System.IO.File]::ReadAllLines($skillPath)
  $bodyStart = 0

  if ($lines.Length -gt 0 -and $lines[0] -match '^---\s*$') {
    # Only treat the block as frontmatter when the closing delimiter exists;
    # an unterminated fence is not frontmatter, so keep the whole file.
    for ($i = 1; $i -lt $lines.Length; $i++) {
      if ($lines[$i] -match '^---\s*$') {
        $bodyStart = $i + 1
        break
      }
    }
  }

  $body = if ($bodyStart -lt $lines.Length) {
    [string]::Join([Environment]::NewLine, $lines[$bodyStart..($lines.Length - 1)])
  } else {
    ""
  }
  $body = $body.TrimEnd([char]13, [char]10)

  $banner = 'ADHD MODE ACTIVE (always-on). The ruleset below applies to every response. ' +
    '"stop adhd mode" turns it off for this session; delete '
  $text = $banner + $flagPath + " to turn always-on off for good.`n`n" + $body + "`n"

  # Write UTF-8 bytes straight to stdout. [Console]::Out encodes through the
  # console code page -- IBM437 on a default en-US Windows PowerShell -- which
  # replaces every non-ASCII character in the ruleset with "?" before the
  # agent sees it. The Node and sh hooks both emit UTF-8.
  $bytes = (New-Object System.Text.UTF8Encoding $false).GetBytes($text)
  $stdout = [Console]::OpenStandardOutput()
  $stdout.Write($bytes, 0, $bytes.Length)
  $stdout.Flush()
} catch {
  # Never block session start.
  exit 0
}
