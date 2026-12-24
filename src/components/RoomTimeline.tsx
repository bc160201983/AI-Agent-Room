import React, { useLayoutEffect, useRef, useState } from 'react';
import {
  AlertCircle,
  ArrowRightLeft,
  ArrowDown,
  Bot,
  Check,
  ChevronDown,
  ChevronRight,
  CircleStop,
  FilePenLine,
  FilePlus2,
  FileX2,
  Flame,
  FolderInput,
  GitFork,
  HelpCircle,
  MessageSquare,
  Minimize2,
  Paperclip,
  Play,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  Workflow,
  X,
} from 'lucide-react';
import {
  AppSettings,
  ConsultationEvent,
  DiffProposal,
  ProviderId,
  Room,
  RoomMessage,
} from '../../shared/types';
import { PROVIDER_IDS, PROVIDER_META } from '../../shared/pricing';
import { duration, LiveRun, liveFor, workingReplies } from '../activity';
import { CouncilPanel, CopyAnswer } from './CouncilPanel';
import { WorkHistory } from './WorkHistory';
import { PlanCards } from './PlanCard';
import { AgentMark } from './Brand';
import { MarkdownView } from './MarkdownView';
import { changeKind, changeLabel, changeSize, proposalFolderIssue, readableDiff } from '../../shared/changes';
import { ChangeSize, Diff } from './InspectorPanel';
import { Tooltip } from './Tooltip';
import { FindBar } from './FindBar';
import { LiveLine } from './LiveLine';
import { currentPlans, type LiveWork } from '../../shared/liveWork';

interface RoomTimelineProps {
  run?: LiveRun;
  // What each agent is doing now, for the line under the latest message.
  live?: LiveWork[];
  // The name of the PC the room is on, when it is another PC's room. It is shown, but changes are applied there.
  remote?: string;
  // How far that PC's clock is ahead of this one's, for the live timers.
  clockSkew?: number;
  room: Room;
  settings: AppSettings;
  isRunning: boolean;
  onSecondOpinion: (messageId: string, target: ProviderId) => void;
  onHandOff: (target: ProviderId) => void;
  onTriggerWarRoom: (messageId: string) => void;
  onSynthesizeCouncil: (messageId: string) => void;
  onRetryCouncilEntry: (messageId: string, providerId: ProviderId) => void;
  onApplyDiff: (proposalId: string) => void;
  onRejectDiff: (proposalId: string) => void;
  onRefreshDiff: (proposalId: string) => void;
  onRevertDiff: (proposalId: string) => void;
  onApplyAll: (proposalIds: string[]) => void;
  onContinue: () => void;
  // Copies the room up to a reply into a new room.
  onFork?: (messageId: string) => void;
  // A number that changes each time Find is asked for, or undefined when it is closed.
  finding?: number;
  onCloseFind?: () => void;
}

export const RoomTimeline: React.FC<RoomTimelineProps> = ({
  run,
  live,
  remote,
  clockSkew,
  room,
  settings,
  isRunning,
  onSecondOpinion,
  onHandOff,
  onTriggerWarRoom,
  onSynthesizeCouncil,
  onRetryCouncilEntry,
  onApplyDiff,
  onRejectDiff,
  onRefreshDiff,
  onRevertDiff,
  onApplyAll,
  onContinue,
  onFork,
  finding,
  onCloseFind,
}) => {
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const lastTop = useRef(0);
  const [jump, setJump] = useState(false);
  function updateFollow() {
    const el = scroller.current;
    if (!el) return;
    // The view also falls behind when a message or the message box grows. Only scrolling up stops following.
    const movedUp = el.scrollTop < lastTop.current;
    lastTop.current = el.scrollTop;
    if (el.scrollHeight - el.scrollTop - el.clientHeight < 50) follow.current = true;
    else if (movedUp) follow.current = false;
    else if (follow.current) el.scrollTop = el.scrollHeight;
    setJump(!follow.current);
  }
  function navigateToResponse(panel: HTMLElement) {
    follow.current = false;
    panel.scrollIntoView({block: 'start'});
    updateFollow();
  }
  function latest() {
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
    follow.current = true;
    setJump(false);
  }
  useLayoutEffect(() => {
    latest();
    const el = scroller.current!;
    const resize = new ResizeObserver(() => {
      if (follow.current) el.scrollTop = el.scrollHeight;
      else if (el.scrollHeight <= el.clientHeight) latest();
    });
    resize.observe(content.current!);
    resize.observe(el);
    return () => resize.disconnect();
  }, []);
  // Sending a message always shows it, even after scrolling up to read.
  const sent = room.messages.filter(m => m.role === 'user').length;
  useLayoutEffect(latest, [sent]);

  const working = workingReplies(run, room.messages, room.workstream);
  // While agents work, the plans in the replies being written sit just above the live line, like a task list.
  // They go back into their replies when the run ends. Council and War Room keep each agent's plan in its column.
  const showLive = isRunning && !!run && !!live?.length;
  const docked = showLive ? room.messages.filter(m => working.has(m.id) && !m.council && !m.warRoom && m.plans?.some(p => p.steps.length)) : [];
  const dockedIds = new Set(docked.map(m => m.id));
  const dockPlans = currentPlans(docked);
  // Where a room became a workstream. Only marked when there was a conversation before it.
  const since = room.workstream?.since;
  const began = since ? room.messages.findIndex(m => m.timestamp >= since) : -1;
  return (
    <div className="thread">
      <div className="timeline" ref={scroller}
        onWheel={e => { if (e.deltaY < 0) follow.current = false; }}
        onScroll={updateFollow}>
        <div className="thread-content" ref={content}>
      {room.messages.map((msg, index) => (<React.Fragment key={msg.id}>
        {index === began && index > 0 && <div className="py-1" role="separator" aria-label="Became a workstream">
          <div className="flex items-center gap-3">
            <div className="h-px flex-1 bg-slate-800" />
            <span className="stream-began inline-flex items-center gap-2 text-[13px] text-slate-400">
              <Workflow className="w-3.5 h-3.5" />Became a workstream. The orchestrator reads the chat above as background
            </span>
            <div className="h-px flex-1 bg-slate-800" />
          </div>
        </div>}
        <MessageCard
          onNavigate={navigateToResponse}
          msg={msg}
          run={liveFor(run, msg, working)}
          room={room}
          settings={settings}
          isRunning={isRunning}
          onSecondOpinion={onSecondOpinion}
          onHandOff={onHandOff}
          onTriggerWarRoom={onTriggerWarRoom}
          onSynthesizeCouncil={onSynthesizeCouncil}
          onRetryCouncilEntry={onRetryCouncilEntry}
          onApplyDiff={onApplyDiff}
          onRejectDiff={onRejectDiff}
          onRefreshDiff={onRefreshDiff}
          onRevertDiff={onRevertDiff}
          onApplyAll={onApplyAll}
          onContinue={onContinue}
          onFork={onFork}
          planDocked={dockedIds.has(msg.id)}
          remote={remote}
        />
      </React.Fragment>))}
        </div>
      </div>
      {jump && <button className="jump-latest" onClick={latest}><ArrowDown size={14}/>Latest</button>}
      {showLive && <div className="live-dock">
        <PlanCards live plans={dockPlans} agent={docked.length === 1 ? docked[0].providerId : undefined}/>
        <LiveLine lines={live!} start={run!.start} status={run!.status} skew={clockSkew}/>
      </div>}
      {finding !== undefined && <FindBar scope={scroller} focusKey={finding} onClose={() => onCloseFind?.()}
        version={room.messages.length + ':' + (room.messages.at(-1)?.content.length ?? 0) + ':' + (room.messages.at(-1)?.steps?.length ?? 0)}/>}
    </div>
  );
};

interface MessageCardProps extends RoomTimelineProps {
  msg: RoomMessage;
  onNavigate: (panel: HTMLElement) => void;
  // The plan shows above the live line instead, while the agents work.
  planDocked?: boolean;
}

const MessageCard: React.FC<MessageCardProps> = ({
  msg,
  onNavigate,
  run,
  room,
  settings,
  isRunning,
  onSecondOpinion,
  onHandOff,
  onTriggerWarRoom,
  onSynthesizeCouncil,
  onRetryCouncilEntry,
  onApplyDiff,
  onRejectDiff,
  onRefreshDiff,
  onRevertDiff,
  onApplyAll,
  onContinue,
  onFork,
  planDocked,
  remote,
}) => {
  const [showOpinionPicker, setShowOpinionPicker] = useState(false);
  const [showHandoffPicker, setShowHandoffPicker] = useState(false);
  const [showBrief, setShowBrief] = useState(false);

  const enabledProviders = PROVIDER_IDS.filter((id) => settings.providers[id].enabled);
  const otherProviders = enabledProviders.filter((id) => id !== msg.providerId);

  if (msg.compactionMarker) {
    return (
      <div className="py-1">
        <div className="flex items-center gap-3">
          <div className="h-px flex-1 bg-slate-800" />
          <button
            onClick={() => setShowBrief((v) => !v)}
            className="inline-flex items-center gap-2 text-[13px] text-slate-400 hover:text-slate-100"
          >
            <Minimize2 className="w-3.5 h-3.5" />
            <span>
              Context Compacted ({msg.compactionMarker.compactedCount} older turns distilled)
            </span>
          </button>
          <div className="h-px flex-1 bg-slate-800" />
        </div>
        {showBrief && (
          <div className="mt-2 mx-auto max-w-2xl rounded-xl border border-slate-800 bg-slate-900 p-3 text-[13px] text-slate-300 whitespace-pre-wrap">
            {room.memory.rollingBrief || msg.compactionMarker.briefPreview}
          </div>
        )}
      </div>
    );
  }

  if (msg.role === 'user') {
    return (
      <div className="user-turn">
        <div>
          <span className="sr-only">You</span>
          <div className="whitespace-pre-wrap">{msg.content}</div>
        </div>
        {!!msg.attachedFiles?.length && <p className="user-files"><Paperclip size={13}/><span>{msg.attachedFiles.join(', ')}</span></p>}
      </div>
    );
  }

  if (msg.role === 'system') {
    return (
      <div className="room-note failed">
        <AlertCircle className="w-4 h-4 shrink-0" />
        <span>{msg.content}</span>
      </div>
    );
  }

  const providerMeta = msg.providerId ? PROVIDER_META[msg.providerId] : null;
  const linkedProposals = (msg.diffProposalIds || [])
    .map((id) => room.diffProposals.find((p) => p.id === id))
    .filter((p): p is DiffProposal => Boolean(p));

  const group = msg.council || msg.warRoom;
  const by = msg.workstream;
  // The orchestrator often acts without writing anything. That is a finished turn, not an interrupted one.
  const finishedStep = !!by && msg.steps?.at(-1)?.state === 'done';
  const facts = [msg.durationMs && duration(msg.durationMs), msg.costUsd && '$' + (msg.costUsd < .01 ? msg.costUsd.toFixed(4) : msg.costUsd.toFixed(2))].filter(Boolean).join(', ');
  const allFacts = [msg.durationMs && (msg.durationMs / 1000).toFixed(1) + 's',
    msg.tokens && msg.tokens.input + msg.tokens.output > 0 && (msg.tokens.input + msg.tokens.output).toLocaleString() + ' tokens',
    msg.costUsd && '$' + msg.costUsd.toFixed(4)].filter(Boolean).join(' · ');
  const waiting = linkedProposals.filter(p => p.status === 'pending' && !proposalFolderIssue(room.workspacePath, p));
  const flagged = waiting.filter(p => p.review && p.review.verdict !== 'approved').length;
  return (
    <div id={'message-' + msg.id} tabIndex={-1} className={group ? 'team-turn' : 'single-turn'}>
      {!group && <header className="single-heading">
        <span className="mark-tile">{msg.providerId ? <AgentMark id={msg.providerId} size={18}/> : <Bot size={18}/>}</span>
        <b>{providerMeta?.shortLabel || 'Assistant'}</b>
        {by ? <span className={'by ' + by.by}>{by.by === 'orchestrator' ? 'Orchestrator' : by.label}</span> : msg.agentRole && <span className="role">{msg.agentRole}</span>}
        {msg.model && !msg.model.startsWith('default') && <small className="model">{msg.model}</small>}
        <div className="spacer"/>
        {msg.content && <CopyAnswer text={msg.content} label="Copy response"/>}
        {onFork && !room.workstream && msg.content && !isRunning && <button className="answer-action" title="Fork from here" aria-label="Fork from here"
          onClick={() => onFork(msg.id)}><GitFork size={14}/></button>}
        {facts && <small className="facts" title={allFacts}>{facts}</small>}
      </header>}

      {/* Banners */}
      {msg.isFallback && (
        <div className="room-note asks">
          <RefreshCw className="w-3.5 h-3.5 shrink-0" />
          <span>
            Auto-fallback from {PROVIDER_META[msg.isFallback.from].shortLabel}:{' '}
            {msg.isFallback.reason}
          </span>
        </div>
      )}

      {msg.isAutoEscalation && !msg.warRoom && (
        <div className="room-note">
          <ArrowRightLeft className="w-3.5 h-3.5 shrink-0" />
          <span>
            {msg.isAutoEscalation.from
              ? `Escalated from ${PROVIDER_META[msg.isAutoEscalation.from].shortLabel}: `
              : ''}
            {msg.isAutoEscalation.reason}
          </span>
        </div>
      )}

      {/* Consultations */}
      {msg.consultations && msg.consultations.length > 0 && (
        <div className="space-y-2">
          {msg.consultations.map((c) => (
            <ConsultationCard key={c.id} consultation={c} />
          ))}
        </div>
      )}

      {group ? <CouncilPanel message={msg} settings={settings} proposals={linkedProposals} busy={isRunning || !!remote}
        run={run} onNavigate={onNavigate} onRetry={onRetryCouncilEntry} onSynthesize={onSynthesizeCouncil}/> : <>
        {!planDocked && <PlanCards live={!!run} plans={msg.plans} agent={msg.providerId}/>}
        <WorkHistory live={!!run} steps={msg.steps} proposals={linkedProposals}/>
        {/* Messages you sent while the agent worked. It read each one before its next step. */}
        {!!msg.notes?.length && <div className="space-y-2" aria-label="Messages you sent while it worked">
          {msg.notes.map(note => <div key={note.id} className="user-turn">
            <div className="whitespace-pre-wrap">{note.text}</div>
            <p className="user-files">Sent while {providerMeta?.shortLabel ?? 'the agent'} worked</p>
          </div>)}
        </div>}
        {msg.content && <MarkdownView text={msg.content}/>}
        {run?.text && run.text !== msg.content && <div className="stream-text"><MarkdownView text={run.text}/></div>}
        {!msg.content && !run?.text && !linkedProposals.length && (run || !finishedStep) && (
          <p className="awaiting">{run ? 'Waiting for response…' : 'Stopped before a response arrived.'}</p>
        )}
      </>}

      {!!msg.stepLimit && !run && (
        <div className="step-limit">
          <CircleStop size={16}/>
          <span>{msg.rereading ? 'Stopped early: it kept asking for what it had already read.'
            : msg.circling ? `Stopped: no agent finished a turn in the last ${msg.stepLimit} steps.`
            : by?.by === 'orchestrator' ? 'Stopped at the app’s limit for one run.'
            : `Stopped at the limit of ${msg.stepLimit} steps for one ${by?.by === 'agent' ? 'task' : 'message'}.`} The work may not be finished.</span>
          {msg === room.messages.at(-1) && !isRunning && <button onClick={onContinue}><Play size={13}/>Continue</button>}
        </div>
      )}

      {/* Linked Diff Proposals */}
      {linkedProposals.length > 0 && (
        <div className="space-y-2 pt-1">
          {!group && !remote && waiting.length > 1 && <div className="apply-all">
            <span>{waiting.length} changes are waiting for you.{flagged > 0 && ' The reviewer asked for changes to ' + flagged + '.'}</span>
            <button disabled={room.readOnlyWorkspace} onClick={() => onApplyAll(waiting.map(p => p.id))}><Check size={13}/>Apply all {waiting.length}</button>
          </div>}
          {linkedProposals.map((proposal) => (
            <InlineDiffCard
              key={proposal.id}
              proposal={proposal}
              named={!!group || proposal.proposedBy !== msg.providerId}
              compact={!!group || (!!room.workstream && proposal.status !== 'pending') || proposal.status === 'withdrawn'}
              folderIssue={remote ? 'Apply or reject it on ' + remote + '.' : proposalFolderIssue(room.workspacePath, proposal)}
              readOnly={room.readOnlyWorkspace}
              viewOnly={!!remote}
              onApply={() => onApplyDiff(proposal.id)}
              onReject={() => onRejectDiff(proposal.id)}
              onRefresh={() => onRefreshDiff(proposal.id)}
              onRevert={() => onRevertDiff(proposal.id)}
            />
          ))}
        </div>
      )}

      {/* Message Actions */}
      {!group && !remote && !room.workstream && msg.content && (
        <div className="turn-actions">
          <div className="relative">
            <Tooltip
              title="Get 2nd Opinion"
              description="Ask another AI model to critique, verify, or improve this exact answer without switching the room lead."
              placement="top"
            >
              <button
                disabled={isRunning}
                onClick={() => {
                  setShowOpinionPicker((v) => !v);
                  setShowHandoffPicker(false);
                }}
                className="turn-action"
              >
                <HelpCircle size={14}/>
                <span>Get 2nd Opinion</span>
              </button>
            </Tooltip>
            {showOpinionPicker && (
              <div className="popup turn-menu">
                {otherProviders.length === 0 ? (
                  <div className="px-2.5 py-2 text-xs text-slate-400">
                    Enable another model in Accounts to consult.
                  </div>
                ) : (
                  otherProviders.map((id) => (
                    <button
                      key={id}
                      onClick={() => {
                        setShowOpinionPicker(false);
                        onSecondOpinion(msg.id, id);
                      }}
                    >
                      Ask {PROVIDER_META[id].shortLabel}
                    </button>
                  ))
                )}
              </div>
            )}
          </div>

          <div className="relative">
            <Tooltip
              title="Hand Off Leadership"
              description="Transfers the lead role to another model and continues the task immediately with full shared memory and invariants."
              placement="top"
            >
              <button
                disabled={isRunning}
                onClick={() => {
                  setShowHandoffPicker((v) => !v);
                  setShowOpinionPicker(false);
                }}
                className="turn-action"
              >
                <ArrowRightLeft size={14}/>
                <span>Hand Off To...</span>
              </button>
            </Tooltip>
            {showHandoffPicker && (
              <div className="popup turn-menu">
                {otherProviders.length === 0 ? (
                  <div className="px-2.5 py-2 text-xs text-slate-400">
                    Enable another model in Accounts to hand off.
                  </div>
                ) : (
                  otherProviders.map((id) => (
                    <button
                      key={id}
                      onClick={() => {
                        setShowHandoffPicker(false);
                        onHandOff(id);
                      }}
                    >
                      Hand off to {PROVIDER_META[id].shortLabel}
                    </button>
                  ))
                )}
              </div>
            )}
          </div>

          {otherProviders.length > 0 && (
            <Tooltip
              title="War Room Rescue"
              description="Summons all other enabled models in parallel with a clean Escalation Packet (excluding dead-ends) and synthesizes the winning fix."
              placement="top"
            >
              <button
                disabled={isRunning}
                onClick={() => onTriggerWarRoom(msg.id)}
                className="turn-action"
              >
                <Flame size={14}/>
                <span>War Room Rescue</span>
              </button>
            </Tooltip>
          )}
        </div>
      )}
    </div>
  );
};

const ConsultationCard: React.FC<{ consultation: ConsultationEvent }> = ({ consultation }) => {
  const [expanded, setExpanded] = useState(true);
  const fromMeta = PROVIDER_META[consultation.fromProvider];
  const toMeta = PROVIDER_META[consultation.toProvider];

  return (
    <div className="rounded-xl border border-slate-700/80 overflow-hidden">
      <button
        onClick={() => setExpanded((v) => !v)}
        className="w-full px-3 py-2 flex items-center justify-between text-[13px] hover:bg-slate-800/40"
      >
        <div className="flex items-center gap-2 text-left">
          {expanded ? (
            <ChevronDown className="w-3.5 h-3.5 text-slate-400" />
          ) : (
            <ChevronRight className="w-3.5 h-3.5 text-slate-400" />
          )}
          <MessageSquare className="w-3.5 h-3.5 text-slate-400" />
          <span className="font-medium text-slate-200">
            {fromMeta.shortLabel} asked {toMeta.shortLabel} for help
          </span>
          <span className="text-slate-400">{consultation.reason}</span>
        </div>
        <span className="text-xs text-slate-500">
          {consultation.tokens.input + consultation.tokens.output} tokens
        </span>
      </button>

      {expanded && (
        <div className="px-3.5 pb-3 pt-2.5 border-t border-slate-800/80 space-y-3 text-[13px]">
          <div className="text-slate-400">
            <span className="font-medium text-slate-300">Question:</span>{' '}
            {consultation.question.slice(0, 500)}
          </div>
          <div>
            <div className="flex items-center gap-2 mb-1 font-medium text-slate-200">
              <AgentMark id={consultation.toProvider} size={15}/>{toMeta.shortLabel} replied
            </div>
            <MarkdownView text={consultation.answer} />
          </div>
        </div>
      )}
    </div>
  );
};

const InlineDiffCard: React.FC<{
  proposal: DiffProposal;
  // Says which agent made the change, when the reply around it doesn't.
  named: boolean;
  compact: boolean;
  folderIssue: string | null;
  readOnly: boolean;
  // Another PC's change: shown, but applied, rejected or refreshed there.
  viewOnly?: boolean;
  onApply: () => void;
  onReject: () => void;
  onRefresh: () => void;
  onRevert: () => void;
}> = ({ proposal, named, compact, folderIssue, readOnly, viewOnly, onApply, onReject, onRefresh, onRevert }) => {
  const [showDiff, setShowDiff] = useState(!compact);
  const kind = changeKind(proposal);
  const Icon = { create: FilePlus2, edit: FilePenLine, delete: FileX2, rename: FolderInput }[kind];

  return (
    <div id={'change-' + proposal.id} tabIndex={-1} className="inline-change">
      <header>
        <div>
          <Icon size={16}/>
          {named && <span className="change-by"><AgentMark id={proposal.proposedBy} size={15}/>{PROVIDER_META[proposal.proposedBy].shortLabel}</span>}
          {kind !== 'edit' && <span className={'change-kind ' + kind}>{{ create: 'New file', delete: 'Delete', rename: 'Rename' }[kind]}</span>}
          <code>{changeLabel(proposal)}</code>
          <ChangeSize {...changeSize(proposal)}/>
        </div>

        <div>
          <span className={'change-status ' + proposal.status}>{proposal.status === 'applied' && <Check size={14}/>}{proposal.status}</span>
          <button className="btn quiet small" onClick={() => setShowDiff((v) => !v)}>
            {showDiff ? 'Hide diff' : 'Show diff'}
          </button>
          {proposal.status === 'pending' && (
            <>
              <Tooltip
                title="Approve & Write to Disk"
                description={
                  folderIssue || (readOnly
                    ? 'Blocked because workspace is locked Read-Only.'
                    : 'Writes this change to your project. You can revert it if the file has not changed.')
                }
                placement="top"
              >
                <button
                  onClick={onApply}
                  disabled={readOnly || !!folderIssue}
                  className="btn primary small"
                >
                  <Check />
                  <span>{kind === 'delete' ? 'Approve & Delete' : 'Approve & Apply'}</span>
                </button>
              </Tooltip>
              {!viewOnly && <Tooltip
                title="Reject Diff"
                description="Discards this edit without touching disk and logs it in Dead-Ends so models don't propose the same broken change again."
                placement="top"
              >
                <button
                  onClick={onReject}
                  className="btn quiet small"
                >
                  <X />
                  <span>Reject</span>
                </button>
              </Tooltip>}
            </>
          )}
          {proposal.status === 'applied' && <button onClick={onRevert} disabled={readOnly || !!folderIssue}
            title={folderIssue || 'Put this file back as it was before the change'}
            className="btn quiet small">
            <RotateCcw />Revert</button>}
        </div>
      </header>

      {proposal.status === 'pending' && <div className="change-note asks">
        {folderIssue ||
          <>{proposal.reviewNote || 'Pending approval'}{!viewOnly && <button className="shrink-0 underline" onClick={onRefresh}>Refresh diff</button>}</>}
      </div>}
      {proposal.status==='withdrawn' && <p className="change-note">The agent undid this change before you answered.</p>}
      {proposal.status==='applied' && <p className="change-note">Verification · {proposal.verification?.status || 'untested'}</p>}
      {proposal.review && (
        <div className={'change-note review' + (proposal.review.verdict === 'approved' ? '' : ' asks')}>
          {proposal.review.verdict !== 'approved' ? (
            <ShieldAlert size={16}/>
          ) : (
            <ShieldCheck size={16}/>
          )}
          <div>
            <b>
              Auto-Review by {PROVIDER_META[proposal.review.reviewerProvider].shortLabel} (
              {proposal.review.verdict.replace('_', ' ')})
            </b>
            <div className="whitespace-pre-wrap">
              {proposal.review.comments}
            </div>
          </div>
        </div>
      )}

      {showDiff && (
        <Diff text={readableDiff(proposal)}/>
      )}
    </div>
  );
};
