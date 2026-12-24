// Writes what the TypeScript app answers for many inputs, so the Rust tests can check that they answer the same.
// Run from the project folder: npm run parity:rust
import fs from 'node:fs';
import * as pricing from '../../shared/pricing';
import * as stream from '../../shared/workstream';
import { runsWithoutAsking } from '../../shared/autonomy';
import { changeKind, changeLabel, changeSize, filesAfter, proposalFolderIssue, readableDiff } from '../../shared/changes';
import { liveWork, nextProgress, type LiveRun } from '../../shared/liveWork';
import { makePlan } from '../../shared/plans';
import { mergeStep, visibleSteps } from '../../shared/workSteps';
import { analyzeContextHealth, formatMemoryForPrompt } from '../../electron/orchestrator/contextManager';
import { duration, stepVerb, visibleCommand, workingReplies } from '../../src/activity';
import type { AgentChoice, ProviderId, Room, WorkStep } from '../../shared/types';

const ids = pricing.PROVIDER_IDS;
const modes = ['api', 'cli'] as const;
const efforts = pricing.REASONING_EFFORTS.map(e => e.id);
const models = [...new Set([...ids.flatMap(id => pricing.PROVIDER_META[id].models), ...Object.keys(pricing.RETIRED_MODELS), ...Object.values(pricing.RETIRED_MODELS),
  '', ' Opus ', 'claude-opus-4-6', 'claude-sonnet-4-6', 'claude-opus-4-5-20251101', 'claude-haiku-4-5', 'claude-opus-4-1', 'claude-3-opus-20240229', 'claude-2.1', 'claude-next',
  'anthropic/claude-opus-5.5', 'anthropic/claude-opus-4.6:beta', 'claude-opus-4-6-high', 'claude-fable-5-1', 'claude-mythos-5-2', 'claude-123', 'claude-0-1', 'claude/5', '5-5',
  'gemini-4-carbon-max', 'gemini-4-neon-max', 'gemini-4-hydrogen-low', 'gemini-2.5-pro', 'gemini-2.5-flash', 'gemini-2.0-flash', 'gemini-1.5-pro', 'gemini-helium', 'gemini-3.1-pro-preview',
  'gpt-5.5-pro', 'gpt-6.2-sol-2026-11-02', 'gpt-6-luna-latest', 'gpt-6.4-sol', 'gpt-7-pro', 'gpt-7-prose', 'o3-pro', 'o3-pro-high', 'gpt-4o-2024-05-13', 'gpt-4o-mini', 'gpt-4-turbo', 'gpt-3.5-turbo', 'gpt-4.1-mini',
  'openai/gpt-6.2-sol:free', 'deepseek/deepseek-r1', 'mistral-large'])];

const catalog = ids.flatMap(id => models.map(model => {
  const { listed, ...rate } = pricing.modelRate(id, model);
  return { id, model, rate, listed, limit: pricing.modelOutputLimit(id, model), note: pricing.priceNote(id, model),
    costs: [[1000, 500], [300_000, 2000]].map(([input, output]) => pricing.estimateCostUsd(id, model, 'api', input, output)),
    efforts: modes.flatMap(mode => [true, false].map(agy => ({ mode, agy, levels: pricing.effortLevels(id, { mode, model }, agy),
      used: efforts.map(reasoningEffort => pricing.effectiveEffort(id, { mode, model, reasoningEffort }, agy)) }))) };
}));

const programs = ['npm test', 'npm run build', 'pnpm lint', 'yarn typecheck --watch', 'bun test a.ts', 'npm run deploy', 'npm run start', 'npm run format', 'npm run clean', 'npm publish', 'npm install', 'npm install -g x', 'npm ci',
  'npx vitest', 'npx rimraf dist', 'npx -c "x"', 'pnpm dlx del-cli a', 'yarn exec tsc', 'bun x cowsay', 'npm exec -- rm a', 'uv run pytest', 'poetry run rm a', 'npm run remove:all', 'npm run test/remove',
  'cargo test', 'cargo fmt', 'cargo fmt --check', 'cargo install x', 'cargo uninstall x', 'cargo run', 'go test ./...', 'go install x', 'dotnet build', 'pytest -q', 'python -m pytest', 'python3 -m unittest x', 'mvn test', 'gradle check', 'make lint', 'make deploy', 'make install',
  'git status', 'git status -sb', 'git status --short x', 'git diff --stat HEAD~2', 'git log -5', 'git log -n 5 --oneline', 'git log --format=%H', 'git add .', 'git commit -m x', 'git push', 'git checkout .', 'git -C .. status', 'git -c a=b log', 'git --no-pager log', 'git reset --hard', 'git clean -fd', 'git stash', 'git diff --output=x', 'git', 'git --version', 'git --exec-path=x status',
  'node --version', 'node a.js', 'node -e "1"', 'node -pe 1', 'node --eval=1', 'node --require x a.js', 'node -', 'node20 -e 1', 'python -c "x"', 'python3.12 -c x', 'python -Ic x', 'py -c x', 'py a.py', 'python -m pip install x', 'python -m pip list', 'pip install x', 'pip3 uninstall x', 'pip list', 'pip3.11 install x', 'ruby -e x', 'perl -i x', 'perl -pie x', 'php -r x', 'sed -i s/a/b/ x', 'sed --in-place x', 'sed -n 1p x', 'deno eval x', 'deno run x', 'bun -e x', 'bun --print x', 'gem install x',
  'rm a', 'rm -rf .', 'RM a', 'del a', 'del/f a', 'del,a', 'C:\\x\\rm.exe a', './rm.sh', 'rm.exe a', 'mv a b', 'cp a b', 'curl x', 'wget x', 'ssh a', 'docker ps', 'gh pr list', 'bash x.sh', 'cmd /c dir', 'powershell x', 'sudo ls', 'env x', 'xargs rm', 'time npm test', 'start x', 'format c:', 'at now', 'kill 1', 'taskkill /f',
  'ls', 'ls -la', 'dir', 'cat a.txt', 'cat ../a', 'cat ..', 'cat a/../b', 'cat ..a', 'cat /etc/passwd', 'cat ~/x', 'cat C:/x', 'cat c:x', 'cat \\\\server\\x', 'type a', 'echo hi', 'echo hi > a', 'echo hi >> a', 'echo hi 2>&1', 'x > /dev/null', 'x 2> /dev/null', 'x > nul', 'x > nullable', 'x >nul 2>&1', 'x < a', 'cat /dev/null', 'cat /dev/nullx',
  'echo $HOME', 'echo `x`', 'echo %PATH%', 'echo ^x', 'echo $(x)', 'echo é', 'a\nrm b', 'a\r', 'echo "a b"', "echo 'rm'", '"rm" a', 'r"m" a', '" rm" a', '""', "''", '"" rm', 'FOO=1 npm test', 'A=b', 'x --out=../y', 'x --out=C:/y', 'x --out=a', 'x -o=/y',
  'npm test && rm a', 'npm test; ls', 'npm test | cat', 'npm test || del a', '(rm a)', 'ls & rm a', 'ls &', '&&', 'npm test && npm run build', 'npm test &&', 'npm  test', ' npm test ', 'npm test --config=../x', 'npm test -- --dir=/x', 'npm test "a b"', 'npm test > a', 'cargo test; true',
  '& { Remove-Item victim -Recurse }', '[IO.Directory]::Delete("src", 1)', 'Get-ChildItem | ForEach-Object {del x}', 'Rename-Item a.txt b.txt', 'mi a b', 'rni a b', 'clc a.ts', 'Restart-Computer', 'Stop-Computer', 'Clear-RecycleBin', 'Add-Content a.ts x', 'Invoke-Command x', 'Get-Content \\Users\\me\\.ssh\\config', 'Set-ItemProperty HKCU:\\Software\\x a 1', 'Get-ItemProperty HKCU:\\Software', 'Get-ChildItem Env:', 'Get-Item Registry::HKEY_USERS', 'yarn global add x', 'npm install --location=global x', 'npx tsx -e "x"', 'pnpm exec node -e "x"', 'uv run python -c "x"', 'tsx --eval x', 'python manage.py flush --noinput', 'pytest --basetemp=src', 'pytest -q --basetemp src', 'go test -exec=rm ./...', 'rg x \\Users\\me', 'Get-ChildItem src', 'Get-Content src/a.ts | Select-String total', 'Set-Location src', 'New-Item src/x', 'rg "\\bword" src', 'npx tsx scripts/a.ts', 'pnpm exec tsc --noEmit', 'npm run env:check', 'Write-Output done',
  'find . -name x', 'find . -delete', 'find . -exec x', 'fd -x x', 'find . -fprintf x', 'find . -name x -global', 'x --global', 'x --system', 'tsc', 'tsc --noEmit', 'tsc --version', 'eslint . --fix', 'eslint --config x', 'x config', 'x a-config-b', 'x a.config', 'x version', 'x token', 'prettier --write .', 'vite build', 'x deploy_now', 'x ship/it', '', '   ', '-', '#rm', 'rm-x', 'x@rm', 'npx x@delete', 'npx a/remove-b', 'corepack enable'];
const levels = ['low', 'medium', 'high', 'full'] as const;
const commands = programs.map(command => ({ command, runs: levels.map(level => runsWithoutAsking(level, command)) }));

const choice = (providerId: ProviderId, model = 'default'): AgentChoice => ({ providerId, model, reasoningEffort: 'max' });
const settings = pricing.createDefaultSettings();
const step = (id: string, extra: Partial<WorkStep> = {}): WorkStep => ({ id, providerId: 'claude', kind: 'read', target: 'a.ts', state: 'done', startedAt: 10, ...extra });
const steps = [step('1', { finishedAt: 90 }), step('2', { state: 'running', startedAt: 20 }), step('3', { finishedAt: 40, kind: 'edit' }), step('4', { startedAt: 60, kind: 'command', state: 'failed' }),
  step('5', { state: 'running', startedAt: 70, kind: 'command', detail: 'Waiting for your approval' }), step('6', { startedAt: 80, providerId: 'gemini' }), step('7', { startedAt: 85, finishedAt: 88 })];
const many = Array.from({ length: 100 }, (_, i) => step('s' + i, i % 7 ? { startedAt: i, finishedAt: 500 - i } : { startedAt: i, state: 'running' }));
const proposal = (extra = {}) => ({ id: 'p', roomId: 'r', filePath: 'a.ts', proposedBy: 'claude' as const, explanation: '', originalContent: 'a', newContent: 'b', status: 'applied' as const, createdAt: 1,
  unifiedDiff: 'Index: a.ts\n====\n--- a.ts\n+++ a.ts\n@@ -1 +1,2 @@\n-a\n+b\n+c\n', ...extra });
const proposals = [proposal(), proposal({ newPath: 'b.ts', workspaceRoot: 'C:\\p' }), proposal({ originalContent: null, workspaceRoot: 'C:\\p', sourceFolder: 'C:\\q' }), proposal({ newContent: null, filePath: 'c.ts', unifiedDiff: '==\r\nx' })];

const run = (extra: Partial<LiveRun> = {}): LiveRun => ({ id: 'run', start: 100, status: '', agent: 'claude', text: '', streams: {}, ...extra });
const base = { id: 'r', name: 'R', messages: [], diffProposals: proposals, workspacePath: 'C:\\p' } as unknown as Room;
const reply = (id: string, extra = {}) => ({ id, role: 'assistant' as const, providerId: 'claude' as const, content: '', timestamp: 150, ...extra });
const plan = makePlan('claude', { source: 'claude', steps: [{ text: ' Do  it ', status: 'completed' }, { id: 'x', text: 'Test', status: 'in_progress', activeText: 'Testing' }, { text: '', status: 'pending' }] }, 160);
const task = (number: number, extra = {}) => ({ id: 't' + number, number, title: 'T' + number, details: '', status: 'todo' as const, costUsd: 0, createdAt: 1, ...extra });
const workstream = { template: 'general' as const, goal: 'G', orchestrator: choice('claude', 'opus'), agent: choice('chatgpt'), agents: [choice('chatgpt'), choice('gemini'), choice('chatgpt', 'x')], parallel: 3, autonomy: 'high' as const, side: [],
  tasks: [task(1, { status: 'doing', agent: 'gemini', startedAt: 120, costUsd: .5 }), task(2, { status: 'doing', agent: 'chatgpt' }), task(3, { status: 'done', costUsd: 2 }), task(4, { status: 'blocked' })] };
const council = (status: string) => ({ entries: [{ providerId: 'claude', status: 'pending' }, { providerId: 'gemini', status }] });
const scenes: { room: Room; run: LiveRun; asking: { providerId: ProviderId; requestedAt: number }[] }[] = [
  { room: base, run: run(), asking: [] },
  { room: base, run: run({ status: 'Compacting history', statusAt: 130 }), asking: [] },
  { room: { ...base, messages: [reply('m', { steps })] }, run: run({ messageId: 'm' }), asking: [{ providerId: 'gemini', requestedAt: 99 }] },
  { room: { ...base, messages: [reply('old', { timestamp: 1, steps }), reply('m', { plans: [plan], steps: [step('1', { finishedAt: 190 })] })] }, run: run({ messageId: 'm' }), asking: [] },
  { room: { ...base, messages: [reply('m', { steps: [step('1', { finishedAt: 190 })] })] }, run: run({ messageId: 'm', text: 'Hi', phaseStartedAt: 170 }), asking: [] },
  { room: { ...base, messages: [reply('m', { council: council('pending') })] }, run: run({ messageId: 'm', streams: { gemini: 'x' }, phaseStartedAt: 140 }), asking: [] },
  { room: { ...base, messages: [reply('m', { council: council('done'), plans: [plan] })] }, run: run({ messageId: 'm', phase: 'judge' }), asking: [] },
  { room: { ...base, messages: [reply('m', { warRoom: { entries: [] } })] }, run: run({ messageId: 'm', phase: 'judge', phaseStartedAt: 170, agent: 'gemini' }), asking: [] },
  { room: { ...base, workstream, messages: [reply('a', { timestamp: 1, workstream: { by: 'agent', taskId: 't1' } }), reply('b', { timestamp: 2, workstream: { by: 'agent', taskId: 't1' } }), reply('c', { workstream: { by: 'orchestrator' }, durationMs: 1200, costUsd: .25 })] } as Room, run: run({ messageId: 'c' }), asking: [] },
] as never;

let live = run();
const progress = [
  { type: 'progress', roomId: 'r', providerId: 'claude', text: 'a', at: 5, messageId: 'm', phase: 'answer' }, { type: 'progress', roomId: 'r', providerId: 'gemini', text: 'b', at: 9, messageId: 'm', phase: 'answer' },
  { type: 'status', roomId: 'r', text: 'Working' }, { type: 'progress', roomId: 'r', providerId: 'claude', text: 'c', messageId: 'n', phase: 'judge' }, { type: 'progress', roomId: 'r', providerId: 'claude', text: 'd', messageId: 'n', phase: 'judge', at: 50 },
] as const;

const branches = ['', ' ', 'a', 'a b', 'feature/x', '.a', 'a/.b', 'a..b', 'a@{b', '@', 'a@', 'a//b', '-a', '/a', 'a/', 'a.', 'a.lock', 'a.lock/b', 'a~1', 'a^', 'a:b', 'a?', 'a*', 'a[b', 'a\\b', 'a\tb', 'a\x07b', 'é', 'x'.repeat(100), 'x'.repeat(101)];
const shown = ['npm test', 'a\r\nb', 'a\tb', 'a\u202eb', 'a\u200bb', 'a\u00a0b', 'a\u0007b', 'a\rb', '\u2028', '\u{e0001}'];

const memory = { goal: 'Ship é😀', invariants: ['a', 'b'], decisions: Array.from({ length: 10 }, (_, i) => 'd' + i), deadEnds: ['x'], filesChanged: Array.from({ length: 20 }, (_, i) => 'f' + i), blockers: ['p', 'q'], rollingBrief: ' Brief ', notes: 'n'.repeat(1300), updatedAt: 1 };
const noMemory = { goal: '', invariants: [], decisions: [], deadEnds: [], filesChanged: [], blockers: [], rollingBrief: '', notes: '', updatedAt: 1 };
const chat = [reply('1', { content: 'é'.repeat(7000) }), reply('2', { compactionMarker: { compactedCount: 1, briefPreview: '' }, content: 'marker' }),
  reply('3', { content: '😀'.repeat(200), consultations: [{ answer: 'y'.repeat(2000) }, { answer: 'z' }] }), reply('4', { warRoom: { entries: [], synthesis: { content: 'w'.repeat(3000) } } })];
const contexts = [[null, noMemory, 0], [null, memory, 9000], ['3', memory, 5000], ['gone', memory, 4000], ['1', noMemory, 24_000]].map(([compactedBeforeMessageId, mem, budget]) => {
  const room = { ...base, messages: chat, memory: mem, compactedBeforeMessageId } as Room;
  return { room, budget, health: analyzeContextHealth(room, budget as number), memory: formatMemoryForPrompt(room.memory) };
});

fs.writeFileSync(new URL('../core/tests/parity.json', import.meta.url), JSON.stringify({
  meta: pricing.PROVIDER_META, roles: pricing.AGENT_ROLES, effortNames: pricing.REASONING_EFFORTS, playbooks: pricing.BUILTIN_PLAYBOOKS, settings, costs: pricing.createEmptyCostSummary(7, 3),
  retired: pricing.RETIRED_MODELS, catalog, commands,
  agy: ['', 'agy', 'AGY.exe', 'C:\\x\\agy.cmd', '/usr/bin/gemini', 'C:\\agy\\gemini.cmd', 'agyx'].map(path => ({ path, agy: pricing.usesAgy({ path }) })),
  templates: stream.workstreamTemplates, branches: branches.map(name => ({ name, problem: stream.branchProblem(name) })),
  suggested: ['Fix the Login!', '', '---', 'É à', 'x'.repeat(60), 'a'.repeat(39) + ' b'].map(name => ({ name, branch: stream.suggestedBranch(name) })),
  setups: [{ agents: [] }, { agents: [choice('claude')], parallel: 0 }, { parallel: 1.5 }, { parallel: 4 }, { parallel: 5 }, { check: 'x'.repeat(501) }, { check: 'npm test' }, { branch: { mode: 'local', name: 'a b' } }, { branch: { mode: 'current', name: 'a b' } }, { branch: { mode: 'github' } }]
    .map(setup => ({ setup, problem: stream.setupProblem(setup as never) })),
  stream: { room: { ...scenes[8].room }, agents: stream.streamAgents(workstream), parallel: [true, false].map(git => stream.streamParallel(workstream, git)), separate: [true, false].map(git => stream.separateCopies(workstream, git)),
    names: workstream.agents.map(a => [stream.modelName(a), stream.effortName(a), stream.effortName(a, settings), stream.effortName(a, settings, false)]), stats: [true, false].map(running => stream.workstreamStats(scenes[8].room, running)) },
  proposals: proposals.map(p => ({ proposal: p, kind: changeKind(p), label: changeLabel(p), size: changeSize(p), text: readableDiff(p), files: filesAfter(['a.ts', 'c.ts', 'a.ts'], p),
    issues: ['C:\\p', 'C:\\q', null].map(folder => proposalFolderIssue(folder, p)) })),
  steps: { steps, many, visible: [true, false].flatMap(l => [1, 4, 10].map(count => visibleSteps(steps, l, count).map(s => s.id))), added: mergeStep(many, step('new')).map(s => s.id), replaced: mergeStep(steps, step('3', { target: 'z' })),
    verbs: [...steps, step('t', { target: 'TASK-3', kind: 'handoff' }), step('t', { target: 'TASK-3', kind: 'memory' })].flatMap(s => (['running', 'done', 'failed', 'stopped', 'skipped'] as const).map(state => ({ step: s, state, verb: stepVerb(s, state) }))) },
  contexts,
  plan, live: scenes.map(s => ({ ...s, lines: liveWork(s.room, s.run, s.asking), working: [...workingReplies(s.run, s.room.messages, s.room.workstream)].sort() })),
  progress: progress.map(event => ({ event, run: live = nextProgress(live, event as never, 77) })),
  commandsShown: shown.map(command => ({ command, shown: visibleCommand(command) })), durations: [0, 999, 1000, 59_999, 60_000, 61_500, 3_725_000].map(ms => ({ ms, text: duration(ms) })),
}, null, 1) + '\n');
