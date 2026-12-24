import path from 'node:path';
import type { CompletionRequest } from './types';
import type { PlanStep, WorkKind } from '../../shared/types';
import { isPlanStatus, type PlanUpdate } from '../../shared/plans';

type Report = NonNullable<CompletionRequest['onWork']>;
type Fields = Record<string, unknown>;
const field = (v: unknown) => typeof v === 'string' ? v : '';
const obj = (v: unknown): Fields => v && typeof v === 'object' ? v as Fields : {};

// Only classify recognizable file operations. Never relay raw shell arguments, tool
// output, prompts, reasoning records or session metadata to the renderer.
function commandAction(command: string): [WorkKind, string] {
  if (/(?:^|[\s'"])(ls|Get-ChildItem|rg\s+--files)(?:\s|$|["'])/i.test(command)) return ['list','Project files'];
  const read = command.match(/(?:^|[\s'"])(?:cat|Get-Content)\s+(?:-(?:Raw|LiteralPath|Path)\s+)*(?:'([\w .\/\\:-]+)'|"([\w .\/\\:-]+)"|((?!-)[\w./\\:-]+))/i);
  if (read) return ['read', read[1] || read[2] || read[3]];
  const search = command.match(/(?:^|[\s'"])(?:rg|grep|Select-String)\s+(?:-[\w-]+\s+)*(?:'([^'\r\n]+)'|"([^"\r\n]+)"|((?!-)[\w./:-]+))/i);
  if (search) return ['search', '“' + (search[1] || search[2] || search[3]) + '”'];
  return ['command','CLI command'];
}

const roomRequest = /<<<TOOL_CALL>>>[\s\S]*?<<<END_TOOL_CALL>>>/g;
const sameRequest = (a: string, b: string) => a.replace(/\s+/g, '') === b.replace(/\s+/g, '');

export const endedEarly = 'The CLI response ended early.';
export const emptyGeminiReply = 'Gemini finished without returning an answer. Retry this response.';
type EventOptions = Pick<CompletionRequest, 'providerId' | 'onWork' | 'onPlan' | 'onProgress' | 'onWriting' | 'cwd' | 'signal'> & {
  nativeReview?: boolean;
};

export class CliEvents {
  private buffer = '';
  private text = '';
  private model = '';
  private error = '';
  private completed = false;
  private inputTokens?: number;
  private outputTokens?: number;
  private pending = new Map<string, ReturnType<Report>>();

  // Plan tool calls wait for their result, so a call the CLI rejected never reaches the plan.
  private planCalls = new Map<string, { name: string; steps?: PlanStep[]; input?: Fields }>();
  // Claude Code's Task tools change one task at a time. Keep the list in creation order.
  private claudeTasks = new Map<string, PlanStep>();
  private lastPlan = '';
  // Room tool requests from earlier messages in this run. An agent can ask in one message and keep working in
  // the next ones. Only the last message is the reply, so without these the requests were lost and the agent
  // waited for results that never came, or said it made an edit that was never made.
  private asked: string[] = [];

  private agyConversation = '';
  private agyStep?: number;
  private agyFinished = new Set<string>();
  private blockedRead = false;
  private followingUp = false;

  constructor(private req: EventOptions) {}

  get turnComplete() { return this.completed; }
  get answerOnly() { return this.followingUp; }
  get blocked() { return this.blockedRead; }

  // Antigravity emits one result per prompt, with cumulative usage. Keep the
  // original conversation, completed actions and counters for one final turn.
  beginAnswerFollowUp() {
    // Stay in this conversation if a native review nevertheless asks for
    // another room tool. A new CLI process would lose all the native reads.
    const requestedTool = this.req.nativeReview && !this.error &&
      ((this.text.includes('<<<TOOL_CALL>>>') && this.text.includes('<<<END_TOOL_CALL>>>')) || (!this.text.trim() && !!this.asked.length));
    if (!this.completed || (!this.blockedRead && !requestedTool) || this.followingUp || this.req.signal?.aborted) return false;
    this.interruptPending();
    this.followingUp = true;
    this.completed = false;
    this.error = '';
    this.text = '';
    this.asked = [];
    this.agyStep = undefined;
    this.start('agy-summary', 'review', this.blockedRead ? 'available evidence after a blocked read' : 'available project evidence');
    return true;
  }

  write(chunk: string) {
    if (this.req.signal?.aborted) return;
    this.buffer += chunk;
    const lines = this.buffer.split(/\r?\n/);
    this.buffer = lines.pop() || '';
    for (const line of lines) {
      if (!line.trim().startsWith('{')) continue;
      let event: Fields;
      try { event = obj(JSON.parse(line)); } catch { continue; }
      if (this.req.providerId === 'claude') this.claude(event);
      else if (this.req.providerId === 'chatgpt') this.codex(event);
      else if (typeof event.event === 'string') this.antigravity(event);
      else this.gemini(event);
    }
  }

  // Starts the next part of the reply. Requests in the part before it still count.
  private replace(text: string) {
    for (const request of this.text.match(roomRequest) ?? []) {
      if (!this.asked.some(earlier => sameRequest(earlier, request))) this.asked.push(request);
    }
    this.text = text;
  }

  private preview(text: string) {
    this.text = text;
    this.req.onWriting?.();
    const visible = text.split('<<<TOOL_CALL>>>', 1)[0].trimEnd();
    if (visible) this.req.onProgress?.(visible.slice(-8000));
  }

  private start(id: string, kind: WorkKind, target: string) {
    if (!id || !this.req.onWork || this.pending.has(id)) return;
    const cwd = this.req.cwd;
    const paths = cwd && /^[a-z]:[\\/]/i.test(cwd) ? path.win32 : path;
    if (cwd && paths.isAbsolute(target)) {
      const rel = paths.relative(cwd, target);
      target = rel.startsWith('..') || paths.isAbsolute(rel) ? paths.basename(target) : rel.replace(/\\/g, '/');
    }
    this.pending.set(id, this.req.onWork(kind, target || 'Workspace'));
  }

  private tool(id: string, name: string, args: Fields) {
    const file = field(args.file_path) || field(args.path) || field(args.dir_path);
    switch (name.toLowerCase()) {
      case 'read': case 'read_file': case 'read_many_files': {
        const offset = Number(args.offset);
        const limit = Number(args.limit);
        const first = offset > 0 ? offset : 1;
        const lines = limit > 0 ? ' · lines ' + first + '–' + (first + limit - 1) : '';
        this.start(id, 'read', (file || 'Project files') + lines);
        break;
      }
      case 'grep': case 'glob': case 'search_file_content':
        this.start(id, 'search', field(args.pattern) || field(args.query) || 'Project files');
        break;
      case 'list_directory': this.start(id, 'list', file || 'Project folder'); break;
      case 'bash': case 'run_shell_command':
        this.start(id, ...commandAction(field(args.command))); break;
    }
  }

  private finish(id: string, failed: boolean) {
    this.pending.get(id)?.(failed ? 'Failed' : 'Completed', failed ? 'failed' : 'done');
    this.pending.delete(id);
  }

  private usage(data: Fields) {
    const input = data.input_tokens ?? data.input;
    const output = data.output_tokens ?? data.output;
    if (typeof input === 'number') this.inputTokens = input;
    if (typeof output === 'number') this.outputTokens = output;
  }

  private claude(e: Fields) {
    if (e.parent_tool_use_id) return;
    if (e.type === 'stream_event') {
      const event = obj(e.event);
      const delta = obj(event.delta);
      if (event.type === 'message_start') this.replace('');
      if (delta.type === 'text_delta') this.preview(this.text + field(delta.text));
    } else if (e.type === 'assistant' || e.type === 'user') {
      const message = obj(e.message);
      if (e.type === 'assistant') this.model = field(message.model) || this.model;
      if (!Array.isArray(message.content)) return;
      const parts = message.content.map(obj);
      const results = parts.filter(part => part.type === 'tool_result').length;
      for (const part of parts) {
        if (part.type === 'tool_use') {
          this.tool(field(part.id), field(part.name), obj(part.input));
          this.claudePlanCall(field(part.id), field(part.name), obj(part.input));
        }
        if (part.type === 'tool_result') {
          this.finish(field(part.tool_use_id), !!part.is_error);
          // tool_use_result is the structured result of the message's only tool result.
          this.claudePlanResult(field(part.tool_use_id), !part.is_error, results === 1 ? obj(e.tool_use_result) : {});
        }
      }
    } else if (e.type === 'result') {
      this.completed = true;
      if (e.is_error || e.subtype !== 'success') this.error = field(e.result) || 'Claude stopped before completing the response.';
      else this.replace(field(e.result));
      this.usage(obj(e.usage));
    }
  }

  private codex(e: Fields) {
    const item = obj(e.item);
    if (e.type === 'turn.completed') {
      this.completed = true;
      this.usage(obj(e.usage));
    } else if (e.type === 'turn.failed') {
      this.error = field(obj(e.error).message) || 'Codex failed to complete the turn.';
    } else if (e.type === 'item.started' || e.type === 'item.updated' || e.type === 'item.completed') {
      // Codex's running to-do list. It reports only whether each step is done.
      if (item.type === 'todo_list' && Array.isArray(item.items)) {
        this.plan({ source: 'codex', doneOnly: true, steps: item.items.map(obj).map(entry =>
          ({ text: field(entry.text), status: entry.completed === true ? 'completed' : 'pending' })) });
      }
      if (item.type === 'command_execution' && e.type !== 'item.updated') {
        const id = field(item.id);
        this.start(id, ...commandAction(field(item.command)));
        if (e.type === 'item.completed') this.finish(id, item.status === 'failed' || !!item.exit_code);
      }
      // Its own connectors and apps, such as one that edits files on the PC. Only their names are shown.
      if (item.type === 'mcp_tool_call' && e.type !== 'item.updated') {
        const id = field(item.id);
        this.start(id, 'command', ([field(item.server), field(item.tool)].filter(Boolean).join(' · ') || 'Tool') + ' (connector)');
        if (e.type === 'item.completed') this.finish(id, item.status === 'failed' || !!item.error);
      }
      if (item.type === 'agent_message' && e.type === 'item.completed') {
        this.replace('');
        this.preview(field(item.text));
      }
    }
  }

  // Antigravity (agy) uses event/step_update envelopes, unlike the gemini CLI.
  // Only public answer deltas and result.response can contribute to the reply.
  private antigravity(e: Fields) {
    if (e.event === 'init') {
      if (this.agyConversation) return;
      this.agyConversation = field(e.conversation_id);
      this.model = field(obj(e.init).model);
      return;
    }
    const data = obj(e.event === 'result' ? e.result : e.step_update);
    const conversation = field(data.conversation_id) || field(e.conversation_id);
    if (conversation && this.agyConversation && conversation !== this.agyConversation) return;
    if (this.completed) return;
    if (e.event === 'result') {
      this.completed = true;
      this.usage(obj(data.usage));
      const result = field(data.response);
      if (result.trim()) this.replace(result);
      if (data.error || (data.status && field(data.status).toUpperCase() !== 'SUCCESS')) {
        this.error = field(data.error) || field(obj(data.error).message) || 'Gemini could not complete the response.';
      } else if (!this.text.trim() && (!this.asked.length || this.followingUp)) {
        const denied = Array.isArray(data.denied_actions) ? data.denied_actions : [];
        this.blockedRead ||= field(data.status).toUpperCase() === 'SUCCESS' && denied.some(item => /^(read_file|view_file)\b/i.test(field(obj(item).action)));
        this.error = this.followingUp && this.blockedRead
          ? 'Gemini returned no answer after a blocked read and one follow-up. Attach the relevant files or paste the missing section in a new message.'
          : this.blockedRead ? 'Gemini returned no answer. A file read was blocked.' : emptyGeminiReply;
      }
      if (this.followingUp) this.finish('agy-summary', !!this.error);
      return;
    }
    if (e.event !== 'step_update') return;
    const index = typeof data.step_index === 'number' ? data.step_index : undefined;
    if (data.step_type === 'agent_response' || (!data.step_type && data.text_delta)) {
      if (index !== undefined && this.agyStep !== index) this.replace('');
      this.agyStep = index;
      const delta = field(data.text_delta);
      if (delta) this.preview(this.text + delta);
      return;
    }
    if (data.step_type !== 'tool' || index === undefined) return;
    const id = 'agy-' + index;
    if (this.agyFinished.has(id)) return;
    const info = obj(data.tool_info);
    const args = obj(info.parameters);
    const name = field(data.tool_name) || field(info.name);
    const file = field(args.Path) || field(args.AbsolutePath) || field(args.DirectoryPath) || field(args.path);
    if (!this.pending.has(id)) {
      this.replace('');
      switch (name) {
        case 'view_file': case 'read_file': this.start(id, 'read', file || 'Project files'); break;
        case 'list_dir': this.start(id, 'list', file || 'Project folder'); break;
        case 'grep_search': case 'find_by_name':
          this.start(id, 'search', field(args.Query) || field(args.Pattern) || field(args.query) || 'Project files');
          break;
        case 'run_command': this.start(id, ...commandAction(field(args.CommandLine))); break;
        default: this.tool(id, name, args);
      }
    }
    const state = field(data.state);
    if (!['DONE', 'ERROR', 'FAILED', 'CANCELLED', 'CANCELED', 'STOPPED'].includes(state)) return;
    this.agyFinished.add(id);
    const close = this.pending.get(id);
    this.pending.delete(id);
    if (!close) return;
    if (state === 'ERROR' || state === 'FAILED' || info.error) close('Failed', 'failed');
    else if (state !== 'DONE') close('Stopped', 'stopped');
    else {
      const first = Number(args.StartLine) || 1;
      const last = Number(args.EndLine);
      close(Number.isSafeInteger(last) && last >= first ? 'Lines ' + first + '–' + last : 'Completed', 'done');
    }
  }

  private gemini(e: Fields) {
    if (e.type === 'init') this.model = field(e.model);
    if (e.type === 'message' && e.role === 'assistant') {
      if (!e.delta) this.replace('');
      this.preview(this.text + field(e.content));
    }
    if (e.type === 'tool_use') {
      this.tool(field(e.tool_id), field(e.tool_name), obj(e.parameters));
      const todos = obj(e.parameters).todos;
      if (e.tool_name === 'write_todos' && Array.isArray(todos)) {
        this.planCalls.set(field(e.tool_id), { name: 'write_todos', steps: todos.map(obj).map(todo =>
          ({ text: field(todo.description), status: todo.status as PlanStep['status'] })) });
      }
      this.replace('');
    }
    if (e.type === 'tool_result') {
      this.finish(field(e.tool_id), e.status === 'error');
      const call = this.planCalls.get(field(e.tool_id));
      this.planCalls.delete(field(e.tool_id));
      if (call?.steps && e.status === 'success') this.plan({ source: 'gemini', steps: call.steps });
    }
    if (e.type === 'result') {
      this.completed = true;
      if (e.status === 'error') this.error = field(obj(e.error).message) || 'Gemini failed to complete the turn.';
      this.usage(obj(e.stats));
    }
  }

  private plan(update: PlanUpdate) {
    if (!this.req.onPlan || this.req.signal?.aborted) return;
    const key = JSON.stringify(update);
    if (key === this.lastPlan) return;
    this.lastPlan = key;
    this.req.onPlan(update);
  }

  // Older Claude Code versions send the whole list with TodoWrite. Newer ones offer TaskCreate,
  // TaskUpdate and TaskList instead, which name tasks by the ids in their results.
  private claudePlanCall(id: string, name: string, input: Fields) {
    if (!id) return;
    if (name === 'TodoWrite' && Array.isArray(input.todos)) {
      this.planCalls.set(id, { name, steps: input.todos.map(obj).map(todo => ({
        text: field(todo.content), status: todo.status as PlanStep['status'], activeText: field(todo.activeForm),
      })) });
    } else if (name === 'TaskCreate' || name === 'TaskUpdate' || name === 'TaskList') {
      this.planCalls.set(id, { name, input });
    }
  }

  private claudePlanResult(id: string, succeeded: boolean, result: Fields) {
    const call = this.planCalls.get(id);
    this.planCalls.delete(id);
    if (!call || !succeeded) return;
    if (call.name === 'TodoWrite') return this.plan({ source: 'claude', steps: call.steps || [] });
    const input = call.input || {};
    if (call.name === 'TaskCreate') {
      const task = obj(result.task);
      const taskId = field(task.id);
      // Without the id a later update could not find the task, so the step would never change.
      if (!taskId) return;
      this.claudeTasks.set(taskId, { id: taskId, text: field(task.subject) || field(input.subject),
        status: 'pending', activeText: field(input.activeForm) });
    } else if (call.name === 'TaskUpdate') {
      const taskId = field(input.taskId);
      const task = this.claudeTasks.get(taskId);
      if (!task || result.success === false) return;
      if (input.status === 'deleted') this.claudeTasks.delete(taskId);
      else this.claudeTasks.set(taskId, {
        ...task,
        ...(field(input.subject) && { text: field(input.subject) }),
        ...(field(input.activeForm) && { activeText: field(input.activeForm) }),
        ...(isPlanStatus(input.status) && { status: input.status }),
      });
    } else {
      if (!Array.isArray(result.tasks)) return;
      const before = this.claudeTasks;
      this.claudeTasks = new Map();
      for (const task of result.tasks.map(obj)) {
        const taskId = field(task.id);
        if (!taskId || !isPlanStatus(task.status)) continue;
        this.claudeTasks.set(taskId, { id: taskId, text: field(task.subject), status: task.status,
          activeText: before.get(taskId)?.activeText });
      }
    }
    this.plan({ source: 'claude', steps: [...this.claudeTasks.values()] });
  }

  private interruptPending() {
    for (const close of this.pending.values()) close('Interrupted', 'stopped');
    this.pending.clear();
  }

  end() {
    this.write('\n');
    this.interruptPending();
    const last = this.text.match(roomRequest) ?? [];
    const earlier = this.asked.filter(request => !last.some(again => sameRequest(again, request)));
    return {
      text: [this.text.trim(), ...earlier].filter(Boolean).join('\n\n'), model: this.model, inputTokens: this.inputTokens, outputTokens: this.outputTokens,
      error: this.error || (!this.completed ? endedEarly : ''),
    };
  }
}

export function parseAgyStreamJson(stdout: string, options: Omit<EventOptions, 'providerId'> = {}) {
  const stream = new CliEvents({ ...options, providerId: 'gemini' });
  stream.write(stdout);
  return stream.end();
}
