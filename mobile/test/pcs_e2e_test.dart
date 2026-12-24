// Pairs with several of the PC app's real phone servers at once. Start each with a fake app behind it, and set
// PHONE_E2E_PCS to "address=code" for each, separated by commas; without it this test is skipped.
import 'dart:io';

import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/notify.dart';
import 'package:agent_room_remote/state.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';

Future<void> until(bool Function() done, String what) async {
  for (var i = 0; i < 400; i++) {
    if (done()) return;
    await Future<void>.delayed(const Duration(milliseconds: 25));
  }
  fail('Waited too long for $what');
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final given = Platform.environment['PHONE_E2E_PCS'];
  test(
    'follows every PC at once, and each command and message reaches its own PC',
    () async {
      HttpOverrides.global = null;
      FlutterSecureStorage.setMockInitialValues({});
      Notifier.instance = Notifier();
      final app = AppState();
      await app.load();
      final names = <String>[];
      for (final (i, row) in given!.split(',').indexed) {
        final [address, code] = row.split('=');
        final pc = await app.paired(await pair(address, code, 'Test phone'), as: 'Test phone');
        await app.rename(pc, 'PC ${i + 1}');
        names.add('PC ${i + 1}');
      }
      await until(() => app.pcs.every((pc) => pc.link == Link.connected && pc.roomsLoaded), 'every line');
      expect(app.pcs.map((pc) => pc.name), names);
      for (final pc in app.pcs) {
        expect(pc.rooms.map((r) => r.name), containsAll(['Login page', 'Release 2.0']));
      }

      // The same room is on every PC; work starts on the first and last only.
      final first = app.pcs.first, last = app.pcs.last;
      await first.remote!.send('r1', 'Run the tests');
      await last.remote!.send('r1', 'Run the tests');
      await until(() => app.approvals.length == 2, 'both commands');
      expect(app.approvals.map((a) => a.$1.name), [first.name, last.name]);
      await until(() => app.working.length == 2, 'both rooms at work');
      expect(app.pcs[1].agents, 0);

      await last.answer(last.approvals.values.single, true);
      await until(() => last.busy.isEmpty, 'the last PC to finish');
      expect(first.approvals, hasLength(1), reason: 'the command on the other PC still waits');
      expect((await last.remote!.room('r1')).messages.last.content, 'Tests pass.');
      await first.remote!.stop('r1');
      await until(() => app.working.isEmpty, 'the first PC to stop');
      expect((await first.remote!.room('r1')).messages.last.content, isNot('Tests pass.'));

      // Removing a PC here removes this phone there.
      final gone = last.connection;
      await app.remove(last);
      await until(() => app.pcs.length == names.length - 1, 'the PC to go');
      final old = Remote(gone);
      var refused = false;
      for (var i = 0; i < 40 && !refused; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 50));
        refused = await old.rooms().then((_) => false, onError: (Object err) => err is ApiError && err.unpaired);
      }
      expect(refused, isTrue);
      expect(app.pcs.every((pc) => pc.link == Link.connected), isTrue);
      old.close();
      app.dispose();
    },
    skip: given == null ? 'Set PHONE_E2E_PCS to run against the PC app.' : null,
    timeout: const Timeout(Duration(seconds: 60)),
  );
}
