import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../drafts.dart';
import '../models.dart';
import '../state.dart';
import '../ui.dart';
import '../widgets.dart';
import 'board.dart';
import 'dock.dart';
import 'github_connect.dart';
import 'github_room.dart';
import 'message.dart';
import 'overview.dart';
import 'side.dart';

// The parts of a room, side by side under its name.
enum Section { chat, aside, board, overview }

// One room on one PC: the conversation, the side chat, a workstream's board, what the room did so far, and the bar where
// you answer and write.
class RoomScreen extends StatefulWidget {
  const RoomScreen({super.key, required this.app, required this.pc, required this.roomId, required this.name});
  final AppState app;
  final Pc pc;
  final String roomId;
  final String name;
  @override
  State<RoomScreen> createState() => _RoomScreenState();
}

class _RoomScreenState extends State<RoomScreen> with TickerProviderStateMixin {
  // Pages over this one, such as an open task, follow it too.
  final _latest = ValueNotifier<RoomDetail?>(null);
  RoomDetail? get _room => _latest.value;
  // The messages on screen. They hold still while you read further up.
  List<Message> _shown = const [];
  String? _error;
  // The replies being written. They change many times a second, so only the conversation follows them.
  final _live = ValueNotifier<Map<String, String>>(const {});
  late final _text = KeptText(widget.app.drafts, _key);
  final _scroll = ScrollController();
  // What you write in the side chat stays apart from a message to the room.
  late final _question = KeptText(widget.app.drafts, '$_key/side');
  List<Section> _sections = const [Section.chat];
  late TabController _tabs = _controller(0);
  StreamSubscription<RemoteEvent>? _events;
  Timer? _reload;
  late OneAtATime _loading = OneAtATime(_fetch);
  final _told = GlobalKey<ScaffoldMessengerState>();
  final _part = GlobalKey();
  bool _sending = false;
  bool _askingAside = false;
  bool _stoppedHere = false;
  bool _acting = false;
  bool _deleting = false;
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
    _events?.cancel();
    _reload?.cancel();
    _text.dispose();
    _question.dispose();
    _scroll.dispose();
    _tabs.dispose();
    _latest.dispose();
    _live.dispose();
    super.dispose();
  }

  TabController _controller(int at) => TabController(length: _sections.length, initialIndex: at, vsync: this)..addListener(() => setState(() {}));

  // An older PC app sends fewer parts, and only an orchestrator has a board.
  void _setSections(RoomDetail room) {
    final next = [Section.chat, if (room.side != null) Section.aside, if (room.orchestrated) Section.board, if (room.overview != null) Section.overview];
    if (listEquals(next, _sections)) return;
    final at = next.indexOf(_sections[_tabs.index]);
    final old = _tabs;
    _sections = next;
    _tabs = _controller(at < 0 ? 0 : at);
    WidgetsBinding.instance.addPostFrameCallback((_) => old.dispose());
  }

  // Says something above the bar where the user writes, so it never covers the button they need next. With the keyboard
  // open on a small phone there is no space left there.
  void _say(Object words) {
    final there = (_part.currentContext?.size?.height ?? 0) > 200 ? _told.currentState : null;
    (there ?? ScaffoldMessenger.of(context)).showSnackBar(SnackBar(content: Text('$words')));
  }

  // Words for the room, after what is already in the message box.
  void _write(String words) {
    final typed = _text.text.trimRight();
    final all = typed.isEmpty ? words : '$typed\n\n$words';
    _text.value = TextEditingValue(
      text: all,
      selection: TextSelection.collapsed(offset: all.length),
    );
    _tabs.animateTo(0);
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
      _live.value = {..._live.value, '${event.data['agent']}': '${event.data['text'] ?? ''}'};
      return;
    }
    if (event.type == 'run' && event.data['state'] != 'started') {
      _live.value = const {};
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
        _setSections(room);
        _latest.value = room;
        if (!_away) _shown = room.messages;
        _error = null;
        _live.value = room.busy ? {...room.live, ..._live.value} : const {};
      });
    } catch (err) {
      if (!mounted || !identical(loading, _loading)) return;
      if (err is ApiError && err.status == 404 && _room != null && !_deleting) return _gone('$err');
      setState(() => _error = '$err');
    }
  }

  // Somebody deleted the room or put it into the archive, and its page goes with it.
  void _gone(String why) {
    final page = ModalRoute.of(context);
    if (page == null || !page.isActive) return;
    unawaited(_pc.refreshRooms());
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(why)));
    Navigator.of(context)
      ..popUntil((route) => route == page)
      ..pop();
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
    if (text.isEmpty) return;
    final busy = _room?.busy ?? false;
    setState(() => _sending = true);
    try {
      await _pc.say(widget.roomId, text, now: busy);
      _text.sent(text);
      if (busy && mounted) {
        _say('Sent. The agents read it at their next step.');
      }
      _stoppedHere = false;
      await _load();
      if (mounted) _toLatest();
    } on ApiError catch (err) {
      if (err.busy && !busy && mounted) {
        // The agents started working while this was being written.
        await _load();
        if (mounted) _say('Agents started working. Send again to pass it to them now.');
      } else if (mounted) {
        _say(err);
      }
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  // Asks beside the work. The answer comes with the room.
  Future<void> _askAside(String text) async {
    if (text.trim().isEmpty) return;
    setState(() => _askingAside = true);
    try {
      await _pc.askAside(widget.roomId, text.trim());
      _question.sent(text);
      await _load();
    } catch (err) {
      if (mounted) _say(err);
    } finally {
      if (mounted) setState(() => _askingAside = false);
    }
  }

  // One press at a time, so a second tap doesn't ask for the same thing again.
  // Stopping never waits for another one.
  Future<void> _act(Future<void> Function(Remote remote) work, {bool atOnce = false}) async {
    if (_acting && !atOnce) return;
    setState(() => _acting = true);
    try {
      await work(_pc.line);
      await _load();
    } catch (err) {
      if (mounted) _say(err);
    } finally {
      if (mounted) setState(() => _acting = false);
    }
  }

  // Pulled down by the user, so they hear it when nothing newer came.
  Future<void> _refresh() async {
    await _load();
    if (mounted && _room != null && _error != null) _say(_error!);
  }

  Future<void> _delete() async {
    final room = _room;
    if (room == null) return;
    final choice = await askDelete(context, room: room.name, pc: _pc.name, workstream: room.workstream, busy: room.busy);
    final remote = _pc.remote;
    if (choice == null || remote == null || !mounted) return;
    setState(() => _deleting = true);
    try {
      await remote.delete(widget.roomId, archive: choice == Away.archive);
      unawaited(_pc.refreshRooms());
      if (!mounted) return;
      _text.clear();
      _question.clear();
      ScaffoldMessenger.of(context)
          .showSnackBar(SnackBar(content: Text(choice == Away.archive ? '${room.name} is in the archive on ${_pc.name}.' : '${room.name} is deleted.')));
      // A task may have been opened over this page while the PC was busy.
      final page = ModalRoute.of(context);
      Navigator.of(context)
        ..popUntil((route) => route == page)
        ..pop();
    } catch (err) {
      if (!mounted) return;
      setState(() => _deleting = false);
      _say(err);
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
    if (sure) await _act((remote) => remote.stop(widget.roomId), atOnce: true);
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
    final section = _sections[_tabs.index];
    final aside = section == Section.aside;
    final chat = _Chat(
      room: room,
      error: _error,
      shown: _shown,
      live: _live,
      scroll: _scroll,
      away: _away,
      fresh: _away && room != null && _shown.lastOrNull?.id != room.messages.lastOrNull?.id,
      onRefresh: _refresh,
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
        actions: [
          if (room?.canDelete ?? false)
            IconButton(
              tooltip: room!.workstream ? 'Delete workstream' : 'Delete room',
              icon: const Icon(Icons.delete_outline_rounded, color: soft),
              onPressed: _deleting || _pc.link != Link.connected ? null : _delete,
            ),
          SizedBox(width: room?.canDelete ?? false ? 6 : 12),
        ],
        // Lying on its side with the keyboard open, the phone has no height left for the tabs.
        bottom: _sections.length > 1 && MediaQuery.sizeOf(context).height - MediaQuery.viewInsetsOf(context).bottom > 340
            ? _Tabs(controller: _tabs, sections: _sections, done: room?.tasksDone ?? 0, total: room?.tasksTotal ?? 0)
            : null,
      ),
      body: LayoutBuilder(
        builder: (context, box) => ScaffoldMessenger(
          key: _told,
          child: Column(
            children: [
              Expanded(
                child: MediaQuery.removePadding(
                  context: context,
                  removeBottom: true,
                  child: Scaffold(
                    key: _part,
                    primary: false,
                    resizeToAvoidBottomInset: false,
                    body: room == null || _sections.length == 1
                        ? chat
                        : TabBarView(
                            controller: _tabs,
                            // The board has its own columns to swipe through.
                            physics: section == Section.board ? const NeverScrollableScrollPhysics() : null,
                            children: [
                              for (final part in _sections)
                                switch (part) {
                                  Section.chat => chat,
                                  Section.aside => SideView(chat: room.side!, orchestrated: room.orchestrated, onAsk: _askAside),
                                  Section.board => BoardView(room: room, latest: _latest, onRefresh: _refresh),
                                  Section.overview => OverviewView(
                                    room: room,
                                    overview: room.overview!,
                                    onRefresh: _refresh,
                                    load: (change) async =>
                                        await _pc.remote?.change(widget.roomId, change.id) ?? (throw ApiError('This PC is no longer connected.')),
                                    github: room.github != null
                                        ? RoomGitHub(key: ValueKey(room.github), pc: _pc, room: room, repo: room.github!, onWords: _write, onChanged: _load)
                                        : _pc.creates
                                        ? RoomConnect(pc: _pc, room: room, onChanged: _load)
                                        : null,
                                  ),
                                },
                            ],
                          ),
                  ),
                ),
              ),
              Dock(
                room: room,
                offline: _pc.state == Link.offline ? _pc.name : null,
                approvals: approvals,
                canContinue: canContinue,
                text: aside ? _question : _text,
                sending: aside ? _askingAside || (room?.side?.answering ?? false) : _sending,
                hint: !aside
                    ? null
                    : room!.orchestrated
                    ? 'Ask the orchestrator'
                    : 'Ask on the side',
                onSend: aside ? () => _askAside(_question.text) : _send,
                onStop: _stop,
                onContinue: _acting ? null : () => _act((remote) => remote.carryOn(widget.roomId)),
                onAnswer: (request, ok) async {
                  await _pc.answer(request, ok);
                  await _load();
                },
                maxHeight: math.max(box.maxHeight * 0.72, math.min(box.maxHeight, 100)),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _Tabs extends StatelessWidget implements PreferredSizeWidget {
  const _Tabs({required this.controller, required this.sections, required this.done, required this.total});
  final TabController controller;
  final List<Section> sections;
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
      labelPadding: const EdgeInsets.symmetric(horizontal: 6),
      indicatorSize: TabBarIndicatorSize.tab,
      indicator: BoxDecoration(color: const Color(0xFF33333A), borderRadius: BorderRadius.circular(11)),
      splashBorderRadius: BorderRadius.circular(11),
      labelColor: textColor,
      unselectedLabelColor: muted,
      labelStyle: const TextStyle(fontFamily: 'Inter', fontSize: 14.5, fontWeight: FontWeight.w600, letterSpacing: -0.1),
      unselectedLabelStyle: const TextStyle(fontFamily: 'Inter', fontSize: 14.5, fontWeight: FontWeight.w500, letterSpacing: -0.1),
      tabs: [
        for (final section in sections)
          // Large text shrinks to its tab, so the count is never cut.
          Tab(
            child: FittedBox(
              fit: BoxFit.scaleDown,
              child: Text(switch (section) {
                Section.chat => 'Chat',
                Section.aside => 'Side chat',
                Section.board => total > 0 ? 'Board $done/$total' : 'Board',
                Section.overview => 'Overview',
              }),
            ),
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
  final ValueListenable<Map<String, String>> live;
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
    return ValueListenableBuilder(valueListenable: widget.live, builder: (context, live, _) => _talk(room, widget.away ? const {} : live));
  }

  Widget _talk(RoomDetail room, Map<String, String> live) {
    final shown = widget.shown;
    if (shown.isEmpty && live.isEmpty) {
      return Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(32),
          child: Text(
            room.orchestrated ? 'Say what you want built. The orchestrator splits it into tasks.' : 'No messages yet. Write the first one below.',
            textAlign: TextAlign.center,
            style: const TextStyle(color: muted, fontSize: 15.5, height: 1.5),
          ),
        ),
      );
    }
    // A reply being written belongs in its message; one the PC hasn't listed yet comes last.
    final writing = Map.of(live)..removeWhere((_, text) => text.trim().isEmpty);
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
