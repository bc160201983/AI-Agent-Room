import { ToolDefinition } from '../providers/types';
import { shellName } from '../services/shell';

export const COLLAB_TOOLS: ToolDefinition[] = [
  {
    name: 'consult_model',
    description:
      'Ask another connected AI model (claude, chatgpt, gemini, ollama, openrouter) for help, debugging insight, or a second opinion when stuck or uncertain.',
    parameters: {
      type: 'object',
      properties: {
        target_provider: {
          type: 'string',
          description: 'The teammate model to ask',
          enum: ['claude', 'chatgpt', 'gemini', 'ollama', 'openrouter'],
        },
        question: {
          type: 'string',
          description: 'Specific question, stack trace, or problem to solve',
        },
        code_or_context: {
          type: 'string',
          description: 'Relevant code snippet, file contents, or terminal output',
        },
        reason: {
          type: 'string',
          description: 'Short reason why help is requested (e.g. "stuck on thread deadlock")',
        },
      },
      required: ['target_provider', 'question', 'reason'],
    },
  },
  {
    name: 'request_handoff',
    description:
      'Hand leadership of the current task over to another model when they are better suited or you cannot resolve a blocker quickly.',
    parameters: {
      type: 'object',
      properties: {
        target_provider: {
          type: 'string',
          description: 'The teammate model to take over',
          enum: ['claude', 'chatgpt', 'gemini', 'ollama', 'openrouter'],
        },
        reason: { type: 'string', description: 'Why handing off' },
        summary: { type: 'string', description: 'What has been tried and what remains' },
      },
      required: ['target_provider', 'reason', 'summary'],
    },
  },
  {
    name: 'search_in_files',
    description:
      'Search text throughout the project. Narrow by directory when possible. Use the returned cursor or offset to continue.',
    parameters: {
      type: 'object',
      properties: {
        query: { type: 'string', description: 'Symbol, function name, error string, or text to search' },
        offset: { type: 'number', description: 'Number of matches to skip' },
        cursor: { type: 'string', description: 'Resume a partial search with the same query and directory' },
        directory: { type: 'string', description: 'Optional relative subdirectory to scope search' },
      },
      required: ['query'],
    },
  },
  {
    name: 'list_files',
    description: 'List files in any project directory. Use recursive for a tree or filter to find paths throughout the folder. Continue with the returned offset.',
    parameters: {
      type: 'object',
      properties: {
        directory: { type: 'string', description: 'Optional relative subdirectory' },
        recursive: { type: 'boolean', description: 'Include nested directories and files' },
        filter: { type: 'string', description: 'Case-insensitive relative path fragment' },
        offset: { type: 'number', description: 'Number of entries to skip' },
      },
    },
  },
  {
    name: 'read_project',
    description: 'Read multiple text files together across the project or a subfolder. Use returned offsets to continue. For a large single file use read_file with line ranges.',
    parameters: {
      type: 'object',
      properties: {
        directory: { type: 'string', description: 'Optional project subdirectory' },
        filter: { type: 'string', description: 'Optional path fragment, e.g. .ts' },
        offset: { type: 'number', description: 'Number of files to skip' },
      },
    },
  },
  {
    name: 'read_file',
    description:
      'Read a file (or specific line slice) from the attached workspace. Pass start_line and end_line for large files to keep context clean. Opening a PNG, JPEG or WebP file shows you the picture itself. A file outside the workspace opens only when the user wrote its full path in this room.',
    parameters: {
      type: 'object',
      properties: {
        path: { type: 'string', description: 'Relative path inside workspace, or the full path of a file the user named' },
        start_line: { type: 'number', description: 'Optional 1-based start line' },
        end_line: { type: 'number', description: 'Optional 1-based end line' },
      },
      required: ['path'],
    },
  },
  {
    name: 'edit_file',
    description:
      'Change part of an existing file by replacing an exact passage. Prefer this for every change to an existing file. The change is shown to the user as a diff. For several changes in one file, call this once for each.',
    parameters: {
      type: 'object',
      properties: {
        path: { type: 'string', description: 'Relative path inside workspace' },
        old_text: { type: 'string', description: 'The exact text to replace, copied from the file without line numbers. It must appear only once, so include a few surrounding lines.' },
        new_text: { type: 'string', description: 'The text to put in its place. Leave it empty to remove the passage.' },
        replace_all: { type: 'boolean', description: 'Set to true to replace every place old_text appears' },
        explanation: { type: 'string', description: 'Brief explanation of the change' },
      },
      required: ['path', 'old_text', 'new_text', 'explanation'],
    },
  },
  {
    name: 'propose_file_edit',
    description:
      'Create a new file, or rewrite a whole file, in the attached workspace (blocked if workspace is locked Read-Only). The change is shown to the user as a diff. To change part of a file, use edit_file instead.',
    parameters: {
      type: 'object',
      properties: {
        path: { type: 'string', description: 'Relative path inside workspace' },
        new_content: { type: 'string', description: 'The complete file content' },
        explanation: { type: 'string', description: 'Brief explanation of the change' },
      },
      required: ['path', 'new_content', 'explanation'],
    },
  },
  {
    name: 'delete_file',
    description: 'Delete one text file from the workspace. The user can review this and get the file back. Check first that nothing still uses it.',
    parameters: {
      type: 'object',
      properties: {
        path: { type: 'string', description: 'Relative path inside workspace' },
        explanation: { type: 'string', description: 'Why the file is no longer needed' },
      },
      required: ['path', 'explanation'],
    },
  },
  {
    name: 'rename_file',
    description: 'Rename or move one text file inside the workspace. This does not update imports or other references, so change those too.',
    parameters: {
      type: 'object',
      properties: {
        path: { type: 'string', description: 'Current relative path' },
        new_path: { type: 'string', description: 'New relative path. Missing folders are created.' },
        explanation: { type: 'string', description: 'Brief explanation of the move' },
      },
      required: ['path', 'new_path', 'explanation'],
    },
  },
  {
    name: 'run_command',
    description:
      'Run a build, test, or shell command inside the attached workspace. The user sees the exact command and must approve it first, so request only commands you need. Repeated failures trigger automatic escalation to teammates. The shell is ' + shellName() + '.',
    parameters: {
      type: 'object',
      properties: {
        command: { type: 'string', description: 'Command to run in workspace' },
      },
      required: ['command'],
    },
  },
  {
    name: 'record_dead_end',
    description:
      'Record a hypothesis or fix that did NOT work so neither you nor collaborating models waste time repeating it.',
    parameters: {
      type: 'object',
      properties: {
        dead_end: { type: 'string', description: 'Concise summary of what was tried and why it failed' },
      },
      required: ['dead_end'],
    },
  },
  {
    name: 'update_memory',
    description: 'Update the shared room TASK_STATE memory board (goal, pinned invariants, decisions, blockers).',
    parameters: {
      type: 'object',
      properties: {
        goal: { type: 'string', description: 'Current primary goal' },
        add_invariant: { type: 'string', description: 'Permanent architectural rule models must never violate' },
        add_decision: { type: 'string', description: 'Key architectural or implementation decision' },
        add_blocker: { type: 'string', description: 'Current blocker if any' },
        resolve_blocker: { type: 'string', description: 'Blocker text to mark resolved' },
        notes: { type: 'string', description: 'Short shared notes' },
      },
    },
  },
];
