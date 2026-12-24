import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../models.dart';
import '../state.dart';
import '../ui.dart';
import '../widgets.dart';
import 'dock.dart';
import 'message.dart';
import 'tasks.dart';

// One room on one PC: the conversation, a workstream's tasks, and the bar where you answer and write.
class RoomScreen extends StatefulWidget {
  const RoomScreen({super.key, required this.app, required this.pc, required this.roomId, required this.name});
  final AppState app;
  final Pc pc;
  final String roomId;
  final String name;
  @override
  State<RoomScreen> createState() => _RoomScreenState();
}

class _RoomScreenState extends State<RoomScreen> with SingleTickerProviderStateMixin {
  RoomDetail? _room;
  // The messages on screen. They hold still while you read further up.
  List<Message> _shown = const [];
  String? _error;
  final Map<String, String> _live = {};
  late final _text = TextEditingController(text: widget.app.drafts[_key]);
  final _scroll = ScrollController();
  late final _tabs = TabController(length: 2, vsync: this);
  StreamSubscription<RemoteEvent>? _events;
  Timer? _reload;
  late OneAtATime _loading = OneAtATime(_fetch);
  bool _sending = false;
  bool _stoppedHere = false;
  bool _away = false;
  late Link _link = widget.pc.link;

  Pc get _pc => widget.pc;
  String get _key => '${_pc.id}/${widget.roomId}';

  @override
  void initState() {
    super.initState();
    widget.app.entered(_pc, widget.roomId);
    widget.app.addListener(_changed);
    _events = _pc.events.listen(_event);
    _scroll.addListener(_scrolled);
    _load();
  }

  @override
  void dispose() {
    widget.app.left(_pc, widget.roomId);
    widget.app.removeListener(_changed);
    if (widget.app.pcs.contains(_pc)) {
      _text.text.trim().isEmpty ? widget.app.drafts.remove(_key) : widget.app.drafts[_key] = _text.text;
    }
    _events?.cancel();
    _reload?.cancel();
    _text.dispose();
    _scroll.dispose();
    _tabs.dispose();
    super.dispose();
  }

  void _changed() {
    if (!mounted) return;
    if (!widget.app.pcs.contains(_pc)) {
      // The PC was removed, and its rooms went with it.
      Navigator.of(context).popUntil((route) => route.isFirst);
      return;
    }
    // Catch up on what happened while the line was down. A request from before may never be answered.
    if (_link != Link.connected && _pc.link == Link.connected) {
      _loading = OneAtATime(_fetch);
      _load();
    }
    _link = _pc.link;
    setState(() {});
  }

  void _scrolled() {
    final away = _scroll.hasClients && _scroll.offset > 320;
    if (away == _away) return;
    setState(() {
      _away = away;
      if (!away) _shown = _room?.messages ?? _shown;
    });
  }

  void _event(RemoteEvent event) {
    if (event.roomId != widget.roomId) return;
    if (event.type == 'live') {
      setState(() => _live['${event.data['agent']}'] = '${event.data['text'] ?? ''}');
      return;
    }
    if (event.type == 'run' && event.data['state'] != 'started') {
      _live.clear();
      _stoppedHere = event.data['state'] == 'stopped';
    }
    // Events that keep coming don't put it off.
    _reload ??= Timer(const Duration(milliseconds: 350), () {
      _reload = null;
      _load();
    });
  }

  Future<void> _load() => _loading();

  Future<void> _fetch() async {
    final remote = _pc.remote;
    if (remote == null || !mounted) return;
    final loading = _loading;
    try {
      final room = await remote.room(widget.roomId);
      if (!mounted || !identical(loading, _loading)) return;
      setState(() {
        _room = room;
        if (!_away) _shown = room.messages;
        _error = null;
        if (!room.busy) {
          _live.clear();
        } else {
          room.live.forEach((agent, text) => _live.putIfAbsent(agent, () => text));
        }
      });
    } catch (err) {
      if (mounted && identical(loading, _loading)) setState(() => _error = '$err');
    }
  }

  void _toLatest() {
    setState(() {
      _shown = _room?.messages ?? _shown;
      _away = false;
    });
    if (!_scroll.hasClients) return;
    MediaQuery.disableAnimationsOf(context) ? _scroll.jumpTo(0) : _scroll.animateTo(0, duration: const Duration(milliseconds: 260), curve: Curves.easeOutCubic);
  }

  Future<void> _send() async {
    final text = _text.text.trim();
    final remote = _pc.remote;
    if (text.isEmpty || remote == null) return;
    final busy = _room?.busy ?? false;
    setState(() => _sending = true);
    try {
      await remote.send(widget.roomId, text, now: busy);
      _text.clear();
      if (busy && mounted) {
        ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Sent. The agents read it at their next step.')));
      }
      _stoppedHere = false;
      await _load();
      if (mounted) _toLatest();
    } on ApiError catch (err) {
      if (err.busy && !busy && mounted) {
        // The agents started working while this was being written.
        await _load();
        if (mounted) showProblem(context, 'Agents started working. Send again to pass it to them now.');
      } else if (mounted) {
        showProblem(context, err);
      }
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  Future<void> _act(Future<void> Function(Remote remote) work) async {
    final remote = _pc.remote;
    if (remote == null) return;
    try {
      await work(remote);
      await _load();
    } catch (err) {
      if (mounted) showProblem(context, err);
    }
  }

  Future<void> _stop() async {
    final sure = await confirm(
      context,
      title: 'Stop the work?',
      body: 'The agents stop at once. You can continue later. A workstream picks up where it stopped.',
      yes: 'Stop',
      no: 'Keep working',
    );
    if (sure) await _act((remote) => remote.stop(widget.roomId));
  }

  @override
  Widget build(BuildContext context) {
    final room = _room;
    final busy = room?.busy ?? false;
    final approvals = {
      for (final r in room?.commands ?? <CommandRequest>[]) r.id: r,
      for (final r in _pc.approvals.values.where((r) => r.roomId == widget.roomId)) r.id: r,
    }.values.toList();
    final canContinue = room != null && !busy && room.canContinue && (room.workstream || _stoppedHere);
    final state = _pc.state == Link.offline
        ? 'offline'
        : busy
        ? '${count(room!.work.isEmpty ? 1 : room.work.length, 'agent')} at work'
        : canContinue
        ? 'stopped'
        : null;
    final workstream = room?.workstream ?? false;
    final chat = _Chat(
      room: room,
      error: _error,
      shown: _shown,
      live: _away ? const {} : _live,
      scroll: _scroll,
      away: _away,
      fresh: _away && room != null && _shown.lastOrNull?.id != room.messages.lastOrNull?.id,
      onRefresh: _load,
      onLatest: _toLatest,
    );
    return Scaffold(
      appBar: AppBar(
        toolbarHeight: 64,
        titleSpacing: 2,
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(room?.name ?? widget.name, maxLines: 1, overflow: TextOverflow.ellipsis),
            const SizedBox(height: 1),
            Text(
              [_pc.name, ?state].join(', '),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 13.5,
                height: 1.35,
                fontWeight: FontWeight.w400,
                letterSpacing: 0,
                color: busy && state != 'offline' ? liveColor : muted,
              ),
            ),
          ],
        ),
        actions: const [SizedBox(width: 12)],
        // Lying on its side with the keyboard open, the phone has no height left for the tabs.
        bottom: workstream && MediaQuery.sizeOf(context).height - MediaQuery.viewInsetsOf(context).bottom > 340
            ? _Tabs(controller: _tabs, done: room!.tasksDone ?? 0, total: room.tasksTotal ?? 0)
            : null,
      ),
      body: LayoutBuilder(
        builder: (context, box) => Column(
          children: [
            Expanded(
              child: workstream
                  ? TabBarView(
                      controller: _tabs,
                      children: [
                        chat,
                        TasksView(room: room!, onRefresh: _load),
                      ],
                    )
                  : chat,
            ),
            Dock(
              room: room,
              offline: _pc.state == Link.offline ? _pc.name : null,
              approvals: approvals,
              canContinue: canContinue,
              text: _text,
              sending: _sending,
              onSend: _send,
              onStop: _stop,
              onContinue: () => _act((remote) => remote.carryOn(widget.roomId)),
              onAnswer: (request, ok) async {
                await _pc.answer(request, ok);
                await _load();
              },
              maxHeight: math.max(box.maxHeight * 0.72, math.min(box.maxHeight, 100)),
            ),
          ],
        ),
      ),
    );
  }
}

// Chat and tasks, side by side under the room's name.
class _Tabs extends StatelessWidget implements PreferredSizeWidget {
  const _Tabs({required this.controller, required this.done, required this.total});
  final TabController controller;
  final int done;
  final int total;
  @override
  Size get preferredSize => const Size.fromHeight(54);
  @override
  Widget build(BuildContext context) => Container(
    height: 42,
    margin: const EdgeInsets.fromLTRB(side, 2, side, 10),
    padding: const EdgeInsets.all(3),
    decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(14)),
    child: TabBar(
      controller: controller,
      dividerColor: Colors.transparent,
      indicatorSize: TabBarIndicatorSize.tab,
      indicator: BoxDecoration(color: const Color(0xFF33333A), borderRadius: BorderRadius.circular(11)),
      splashBorderRadius: BorderRadius.circular(11),
      labelColor: textColor,
      unselectedLabelColor: muted,
      labelStyle: const TextStyle(fontFamily: 'Inter', fontSize: 14.5, fontWeight: FontWeight.w600, letterSpacing: -0.1),
      unselectedLabelStyle: const TextStyle(fontFamily: 'Inter', fontSize: 14.5, fontWeight: FontWeight.w500, letterSpacing: -0.1),
      tabs: [
        for (final text in ['Chat', total > 0 ? 'Tasks, $done of $total done' : 'Tasks'])
          // Large text shrinks to its tab, so the count is never cut.
          Tab(
            child: FittedBox(fit: BoxFit.scaleDown, child: Text(text)),
          ),
      ],
    ),
  );
}

class _Chat extends StatefulWidget {
  const _Chat({
    required this.room,
    required this.error,
    required this.shown,
    required this.live,
    required this.scroll,
    required this.away,
    required this.fresh,
    required this.onRefresh,
    required this.onLatest,
  });
  final RoomDetail? room;
  final String? error;
  final List<Message> shown;
  final Map<String, String> live;
  final ScrollController scroll;
  final bool away;
  // Something was said since the messages on screen.
  final bool fresh;
  final Future<void> Function() onRefresh;
  final VoidCallback onLatest;
  @override
  State<_Chat> createState() => _ChatState();
}

class _ChatState extends State<_Chat> with AutomaticKeepAliveClientMixin {
  @override
  bool get wantKeepAlive => true;

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final room = widget.room;
    if (room == null) {
      return Center(
        child: widget.error == null
            ? const Ring(size: 26)
            : Padding(
                padding: const EdgeInsets.all(20),
                child: SingleChildScrollView(
                  child: Note(text: widget.error!, action: 'Try again', onAction: widget.onRefresh),
                ),
              ),
      );
    }
    final shown = widget.shown;
    if (shown.isEmpty && widget.live.isEmpty) {
      return Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(32),
          child: Text(
            room.workstream ? 'Say what you want built. The orchestrator splits it into tasks.' : 'No messages yet. Write the first one below.',
            textAlign: TextAlign.center,
            style: const TextStyle(color: muted, fontSize: 15.5, height: 1.5),
          ),
        ),
      );
    }
    // A reply being written belongs in its message; one the PC hasn't listed yet comes last.
    final writing = Map.of(widget.live)..removeWhere((_, text) => text.trim().isEmpty);
    final replies = <String, String>{};
    for (final message in shown.reversed.takeWhile((m) => m.role != 'user')) {
      final text = message.content.trim().isEmpty ? writing.remove(message.agent) : null;
      if (text != null) replies[message.id] = text;
    }
    final extra = writing.entries.toList();
    return Stack(
      children: [
        RefreshIndicator(
          color: ink,
          backgroundColor: paper,
          onRefresh: widget.onRefresh,
          child: ListView.builder(
            controller: widget.scroll,
            reverse: true,
            physics: const AlwaysScrollableScrollPhysics(),
            padding: const EdgeInsets.fromLTRB(side, 16, side, 22),
            itemCount: extra.length + shown.length + (room.earlier > 0 ? 1 : 0),
            itemBuilder: (context, index) {
              if (index < extra.length) {
                final entry = extra[extra.length - 1 - index];
                return Padding(
                  padding: const EdgeInsets.only(top: 26),
                  child: Writing(agent: entry.key, text: entry.value),
                );
              }
              final at = shown.length - 1 - (index - extra.length);
              if (at < 0) {
                return Text(
                  room.earlier == 1 ? '1 earlier message is on the PC' : '${room.earlier} earlier messages are on the PC',
                  textAlign: TextAlign.center,
                  style: const TextStyle(color: muted, fontSize: 13.5),
                );
              }
              final message = shown[at];
              return Padding(
                key: ValueKey(message.id),
                padding: EdgeInsets.only(top: at == 0 && room.earlier == 0 ? 0 : 26),
                child: MessageView(message: message, live: replies[message.id], latest: at == shown.length - 1),
              );
            },
          ),
        ),
        if (widget.away)
          Positioned(
            right: 16,
            bottom: 12,
            child: FilledButton.icon(
              onPressed: widget.onLatest,
              style: FilledButton.styleFrom(
                backgroundColor: const Color(0xFF33333A),
                foregroundColor: textColor,
                minimumSize: const Size(48, 44),
                padding: EdgeInsets.symmetric(horizontal: widget.fresh ? 16 : 12),
                shape: const StadiumBorder(),
                elevation: 4,
              ),
              icon: const Icon(Icons.arrow_downward_rounded, size: 19, semanticLabel: 'Go to the latest message'),
              label: Text(widget.fresh ? 'New messages' : 'Latest'),
            ),
          ),
      ],
    );
  }
}
