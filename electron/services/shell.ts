import fs from 'node:fs';
import path from 'node:path';

// How a command is run here. Agents are told which shell it is, because PowerShell and sh differ.
export interface Shell { program: string; args: (command: string) => string[] }

const windows = process.platform === 'win32';

// Windows looks for a program in the current folder first, which here is the user's project. A project could hold its
// own git.exe that way. This turns that off for what the app starts itself. The user's own commands work as always.
const here = 'NoDefaultCurrentDirectoryInExePath';
const alreadySet = here in process.env;
export function onlyInstalledPrograms() { process.env[here] ??= '1'; }
export function commandEnv() {
  if (alreadySet) return process.env;
  const env = { ...process.env };
  delete env[here];
  return env;
}
const systemRoot = process.env.SystemRoot || 'C:\\Windows';
// By full path, so a program with the same name in the project folder is never started.
const powershell5 = path.join(systemRoot, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe');
const cmd = path.join(systemRoot, 'System32', 'cmd.exe');

let found: string | null | undefined;
function powershell7() {
  if (found === undefined) {
    const folders = [...(process.env.PATH ?? process.env.Path ?? '').split(path.delimiter), path.join(process.env.ProgramFiles || 'C:\\Program Files', 'PowerShell', '7')];
    found = folders.filter(folder => path.isAbsolute(folder)).map(folder => path.join(folder, 'pwsh.exe')).find(file => fs.existsSync(file)) ?? null;
  }
  return found;
}

// Text in other languages arrives as it was written. Windows PowerShell blocks every script by default, npm's own
// launcher included, so for this command it allows the ones on this PC. A policy someone chose stays as it is.
const setup = 'try { [Console]::OutputEncoding = $OutputEncoding = [Text.UTF8Encoding]::new($false); ' +
  "if ((Get-ExecutionPolicy) -eq 'Restricted') { Set-ExecutionPolicy RemoteSigned -Scope Process -Force } } catch { }\n";

// PowerShell says 1 for every command that failed. This passes on the number that the program itself gave.
const ending = '\nif (!$?) { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }';

// Windows PowerShell can't read && and ||. The Command Prompt can, so it runs lines that hold nothing only PowerShell knows.
export function forCommandPrompt(command: string) {
  const bare = command.replace(/"[^"]*"/g, '""');
  return /&&|\|\|/.test(bare) && !/[$`'{}@;\n]/.test(command)
    && !/(^|[&|]\s*)(add|clear|convert\w*|copy|foreach|format|get|invoke|join|measure|move|new|out|remove|rename|resolve|select|set|sort|start|stop|tee|test|where|write)-[a-z]+\b/i.test(bare);
}

export function shellFor(command: string): Shell {
  if (!windows) return { program: '/bin/sh', args: text => ['-c', text] };
  const newer = powershell7();
  // The whole line is passed as it is. See runCommand, which doesn't quote it again.
  if (!newer && forCommandPrompt(command)) return { program: cmd, args: text => ['/d', '/s', '/c', '"chcp 65001>nul & ' + text + '"'] };
  return { program: newer ?? powershell5, args: text => ['-NoProfile', '-NonInteractive', '-Command', setup + text + ending] };
}

export const isCommandPrompt = (shell: Shell) => shell.program === cmd;

export function shellName() {
  if (!windows) return 'sh';
  return powershell7() ? 'PowerShell 7' : 'Windows PowerShell 5.1';
}
