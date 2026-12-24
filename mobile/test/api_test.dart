// Talks to the PC app's real phone server. Start it with a fake app behind it and set
// PHONE_E2E to its address and PHONE_CODE to the pairing code it shows; without them these tests are skipped.
import 'dart:io';

import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/models.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  final address = Platform.environment['PHONE_E2E'];
  final code = Platform.environment['PHONE_CODE'];
  final skip = address == null || code == null ? 'Set PHONE_E2E and PHONE_CODE to run against the PC app.' : null;

  test('reads addresses the way people type them', () {
    expect(normalizeAddress('100.101.5.7'), '100.101.5.7:47821');
    expect(normalizeAddress(' http://100.101.5.7:5000/ '), '100.101.5.7:5000');
    expect(normalizeAddress('my-pc'), 'my-pc:47821');
    expect(normalizeAddress(''), '');
  });

  test(
    'pairs, follows a room, approves a command and stops',
    () async {
      await expectLater(pair(address!, 'WRONGCOD', 'Test phone'), throwsA(isA<ApiError>().having((e) => e.message, 'message', contains('tries left'))));
      final connection = await pair(address, code!, 'Test phone');
      expect(connection.key.length, greaterThan(30));
      final remote = Remote(connection);

      final rooms = await remote.rooms();
      expect(rooms.map((r) => r.name), containsAll(['Login page', 'Release 2.0']));
      final release = rooms.firstWhere((r) => r.workstream);
      expect(release.tasksTotal, 2);
      expect(release.tasksDone, 1);

      final detail = await remote.room(release.id);
      expect(detail.goal, 'Ship version 2.0');
      expect(detail.tasks.last.stoppedPartway, isTrue);
      expect(detail.canContinue, isTrue);

      final events = <RemoteEvent>[];
      final sub = remote.events().listen(events.add);
      Future<RemoteEvent> next(bool Function(RemoteEvent) match) async {
        for (var i = 0; i < 100; i++) {
          final found = events.where(match);
          if (found.isNotEmpty) return found.first;
          await Future<void>.delayed(const Duration(milliseconds: 50));
        }
        throw StateError('No such event. Got ${events.map((e) => e.type).toList()}');
      }

      await next((e) => e.type == 'connected');
      await remote.send('r1', 'Run the tests too');
      await next((e) => e.type == 'run' && e.data['state'] == 'started');
      final live = await next((e) => e.type == 'live');
      expect(live.data['text'], 'Looking at the tests');
      final asked = await next((e) => e.type == 'command');
      final request = CommandRequest.fromJson(Map<String, dynamic>.from(asked.data['request'] as Map));
      expect(request.command, 'npm test');

      final busy = await remote.room('r1');
      expect(busy.busy, isTrue);
      expect(busy.commands.single.id, request.id);
      expect(busy.work.first.text, 'Waiting for your approval');
      // The live line's timers count from when the agent asked, by the PC's clock.
      expect(DateTime.now().difference(busy.work.first.since!).inSeconds, inInclusiveRange(0, 5));
      expect(DateTime.now().difference(busy.started!).inSeconds, inInclusiveRange(0, 5));
      // The plan of the reply being written comes with each step's state.
      expect(busy.plans.single.steps.map((s) => s.status), ['completed', 'in_progress', 'pending']);
      expect(busy.plans.single.current?.active, 'Running the tests');
      await expectLater(remote.send('r1', 'Use port 3000'), throwsA(isA<ApiError>().having((e) => e.busy, 'busy', isTrue)));
      await remote.send('r1', 'Use port 3000', now: true);
      expect((await remote.room('r1')).messages.last.notes, ['Use port 3000']);

      await remote.answer(request.id, true);
      await next((e) => e.type == 'command_done');
      await next((e) => e.type == 'run' && e.data['state'] == 'finished');
      final done = await remote.room('r1');
      expect(done.busy, isFalse);
      expect(done.plans, isEmpty);
      expect(done.messages.last.content, 'Tests pass.');
      expect(done.messages.first.content, 'Fix the login page');

      await remote.carryOn(release.id);
      await next((e) => e.type == 'run' && e.roomId == release.id && e.data['state'] == 'started');
      final asked2 = await next((e) => e.type == 'command' && e.roomId == release.id);
      expect(asked2.roomId, release.id);
      await remote.stop(release.id);
      await next((e) => e.type == 'run' && e.roomId == release.id && e.data['state'] == 'stopped');

      await sub.cancel();
      remote.close();
      final stranger = Remote(Connection(id: 'x', host: connection.host, key: 'x' * 43, pc: 'PC'));
      await expectLater(stranger.rooms(), throwsA(isA<ApiError>().having((e) => e.unpaired, 'unpaired', isTrue)));
    },
    skip: skip,
    timeout: const Timeout(Duration(seconds: 60)),
  );
}
