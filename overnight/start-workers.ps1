# Starts a worker as an independent background Claude Code process and shows it in a Windows Terminal tab.
#   powershell -File overnight\start-workers.ps1 -Role engine|ui|tester [-AttachOnly <id>]
# Closing the tab does not stop the worker. `claude agents` lists them, `claude logs <id>` prints one's screen.
param([Parameter(Mandatory)][ValidateSet('engine', 'ui', 'tester')][string]$Role, [string]$AttachOnly)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$claude = Join-Path $env:USERPROFILE '.local\bin\claude.exe'
$tree = @{ engine = 'engine-ac21cc'; ui = 'ui-51aae2'; tester = 'tester' }[$Role]
# The tester follows a script; the others design and debug.
$model = if ($Role -eq 'tester') { @('--model', 'haiku') } else { @('--model', 'sonnet', '--effort', 'high') }
$dir = Join-Path $root ".claude\worktrees\$tree"
# A worker must not take itself for a child of the session that starts it.
Get-ChildItem env: | Where-Object { $_.Name -match '^CLAUDE' -and $_.Name -ne 'CLAUDE_CODE_SUBAGENT_MODEL' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
Set-Location $dir
$id = $AttachOnly
if (-not $id) {
    $prompt = "You are the Proofcell $Role worker. Read the file '$root\overnight\roles\$Role.md' and carry it out now, on your own, for the whole night."
    $said = & $claude --bg --name "Proofcell $Role worker" @model --permission-mode auto --strict-mcp-config "--add-dir=$root\overnight" $prompt | Out-String
    $said
    $id = [regex]::Match(($said -replace '\x1b\[[0-9;]*m', ''), '\b[0-9a-f]{8}\b').Value
    if (-not $id) { throw 'claude did not print a session id' }
}
& "$env:LOCALAPPDATA\Microsoft\WindowsApps\wt.exe" -w proofcell-workers new-tab --title "Proofcell $Role" --suppressApplicationTitle -d $dir $claude attach $id
"started $Role as $id"
