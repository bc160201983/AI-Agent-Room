// Goes through GitHub on the PC app's real phone server, with a stand-in for GitHub's program behind it. Set PHONE_GITHUB
// to "address=code" and PHONE_GITHUB_FILE to a file on that PC for the release, or PHONE_CREATE to "address=code" of a PC
// whose rooms aren't on GitHub yet; without them these tests are skipped.
import 'dart:io';

import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/desk.dart';
import 'package:agent_room_remote/github.dart';
import 'package:agent_room_remote/notify.dart';
import 'package:agent_room_remote/state.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';

Future<void> until(bool Function() done, String what) async {
  for (var i = 0; i < 600; i++) {
    if (done()) return;
    await Future<void>.delayed(const Duration(milliseconds: 25));
  }
  fail('Waited too long for $what');
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final given = Platform.environment['PHONE_GITHUB'];
  test(
    'follows a project, answers, sorts, merges and publishes through the PC',
    () async {
      HttpOverrides.global = null;
      FlutterSecureStorage.setMockInitialValues({});
      Notifier.instance = Notifier();
      final app = AppState();
      await app.load();
      final [address, code] = given!.split('=');
      final pc = await app.paired(await pair(address, code, 'Test phone'), as: 'Test phone');
      await until(() => pc.link == Link.connected && pc.roomsLoaded && pc.github, 'the line and GitHub');
      final remote = pc.remote!;
      final choices = [for (final row in await remote.github('/github/choices') as List) ProjectChoice.fromJson(Map<String, dynamic>.from(row as Map))];
      expect(choices.map((c) => c.repo), contains('mira/Night-Sky'));
      await remote.github('/github/follow', {'repo': 'mira/Night-Sky'});
      await until(() => pc.projects.length == 1 && pc.projects.single.issues == 15, 'the project');

      final Desk desk = pc.desk('mira/Night-Sky');
      var told = 0;
      desk.addListener(() => told++);
      await desk.load();
      await until(() => desk.page?.overview != null, 'the page');
      final page = desk.page!.overview!;
      expect((page.issueCount, page.pullCount, page.mayWrite, page.branch, page.releases.first.tag), (15, 2, true, 'main', 'v0.5.1'));
      expect(desk.page!.writers, isNotEmpty);

      // An issue: a reply, an agent's words, labels, closing and opening again.
      var issue = await desk.issue(63);
      expect((issue.title, issue.said.length), ('Stars vanish after midnight', 1));
      await desk.act({'do': 'comment', 'number': 63, 'text': 'Thanks, I can see it too.'});
      expect((await desk.issue(63)).said.last.body, 'Thanks, I can see it too.');
      await desk.act({'do': 'write', 'number': 63, 'hint': 'Ask for the version'});
      await until(() => desk.page!.replies.containsKey(63), 'the reply of the agent');
      expect(desk.page!.replies[63]!.text, isNotEmpty);
      await desk.act({'do': 'keepReply', 'number': 63, 'text': 'Which version do you use?'});
      expect(desk.page!.replies[63]!.text, 'Which version do you use?');
      await desk.act({'do': 'dropReply', 'number': 63});
      expect(desk.page!.replies, isEmpty);
      await desk.act({
        'do': 'label',
        'number': 63,
        'labels': ['bug', 'enhancement'],
      });
      expect((await desk.issue(63)).labels.map((l) => l.name), containsAll(['bug', 'enhancement']));
      await desk.act({'do': 'close', 'number': 62, 'reason': 'not_planned'});
      issue = await desk.issue(62);
      expect((issue.open, issue.reason), (false, 'not_planned'));
      await desk.act({'do': 'reopen', 'number': 62});
      expect((await desk.issue(62)).open, isTrue);
      final made = await desk.act({
        'do': 'newIssue',
        'title': 'Rain falls upwards',
        'text': 'Only in v0.5.1.',
        'labels': ['bug'],
      });
      expect((await desk.issue(made!)).title, 'Rain falls upwards');
      expect((await desk.findIssues('moon', 'open')).map((i) => i.number), contains(74));
      final brief = await desk.brief(63);
      expect((brief.name, brief.branch), ('Stars vanish after midnight', 'fix/63-stars-vanish-after-midnight'));

      // Sorting only suggests, until what is ticked is applied.
      await desk.act({'do': 'sort', 'agent': desk.page!.writers.first});
      await until(() => desk.page!.sort != null, 'the sorting');
      final rows = desk.page!.sort!.rows;
      expect(rows.length, greaterThan(10));
      final keep = rows.first.number;
      await desk.act({
        'do': 'tick',
        'numbers': [for (final row in rows.skip(1)) row.number],
        'on': false,
      });
      expect(desk.page!.sort!.rows.where((row) => row.on).map((row) => row.number), [keep]);
      await desk.act({'do': 'apply'});
      await until(() => desk.page!.sort == null || !desk.page!.jobs.contains('apply') && desk.page!.sort!.rows.length < rows.length, 'the ticked one');
      await desk.act({'do': 'dropSort'});
      expect(desk.page!.sort, isNull);

      // A pull request: its changes, a refusal, and the merge.
      final pull = await desk.pull(76);
      expect((pull.fit, pull.fixes.single.$1, pull.count), ('clean', 63, 3));
      expect((await desk.changes(76)).length, greaterThan(1));
      await expectLater(desk.act({'do': 'merge', 'number': 75, 'head': 'something-old', 'way': 'merge'}), throwsA(isA<ApiError>()));
      await desk.act({'do': 'merge', 'number': 76, 'head': pull.head, 'way': desk.page!.overview!.ways.first});
      expect((await desk.pull(76)).merged, isTrue);
      await until(() => desk.page!.overview!.pullCount == 1, 'the shorter list');
      await desk.act({'do': 'closePull', 'number': 75});
      expect((await desk.pull(75)).open, isFalse);
      await desk.act({'do': 'reopenPull', 'number': 75});
      final another = await desk.act({'do': 'newPull', 'title': 'Draw clouds once', 'text': '', 'branch': 'clouds', 'base': 'main'});
      expect((await desk.pull(another!)).branch, 'clouds');

      // A release with a file of the PC: begun, written by an agent, kept as a draft, then shown to everyone.
      final release = NewRelease.fromJson({
        'tag': 'v0.5.2',
        'title': 'v0.5.2 midnight fix',
        'from': 'main',
        'notes': '',
        'files': [Platform.environment['PHONE_GITHUB_FILE']],
        'pre': true,
      });
      try {
        await desk.act({'do': 'keepRelease', 'release': release.toJson()});
      } on ApiError catch (err) {
        // A phone can't choose files of the PC, so it says so. The files are added on the PC.
        printOnFailure('$err');
        await desk.act({'do': 'keepRelease', 'release': (release.toJson()..['files'] = <String>[])});
      }
      await desk.act({'do': 'notes'});
      await until(() => desk.page!.release?.notes.isNotEmpty ?? false, 'the notes');
      await desk.act({'do': 'release', 'draft': true});
      await until(() => desk.page!.release == null && desk.page!.overview!.releases.first.draft, 'the draft on GitHub');
      await desk.act({'do': 'publish', 'tag': 'v0.5.2'});
      await until(() => !desk.page!.overview!.releases.firstWhere((r) => r.tag == 'v0.5.2').draft, 'the release for everyone');

      // A room whose folder is that project.
      final room = pc.rooms.first.id;
      var beside = Beside.fromJson(Map<String, dynamic>.from(await remote.github('/rooms/$room/github') as Map));
      expect((beside.repo, beside.followed, beside.issue, beside.open.length > 5), ('mira/Night-Sky', true, null, true));
      final words = Brief.fromJson(Map<String, dynamic>.from(await remote.github('/rooms/$room/github/issue', {'number': 73}) as Map));
      expect((words.number, words.goal.contains('Slow with many stars')), (73, true));
      beside = Beside.fromJson(Map<String, dynamic>.from(await remote.github('/rooms/$room/github') as Map));
      expect(beside.issue!.number, 73);
      expect(await remote.github('/rooms/$room/github/issue', {'number': null}), isNull);

      expect(told, greaterThan(10));
      await desk.act({'do': 'unfollow'});
      await until(() => pc.projects.isEmpty, 'an empty list');
      app.dispose();
    },
    skip: given == null ? 'Set PHONE_GITHUB to try a real PC app' : false,
    timeout: const Timeout(Duration(minutes: 2)),
  );

  final empty = Platform.environment['PHONE_CREATE'];
  test(
    'connects rooms and makes projects through the PC',
    () async {
      HttpOverrides.global = null;
      FlutterSecureStorage.setMockInitialValues({});
      Notifier.instance = Notifier();
      final app = AppState();
      await app.load();
      final [address, code] = empty!.split('=');
      final pc = await app.paired(await pair(address, code, 'Test phone'), as: 'Test phone');
      await until(() => pc.link == Link.connected && pc.roomsLoaded && pc.creates, 'the line and GitHub');
      final remote = pc.remote!;
      String room(String name) => pc.rooms.firstWhere((r) => r.name == name).id;
      final (shop, talk) = (room('Shop cart'), room('Plans for spring'));
      Future<First> first(String path) async => First.fromJson(Map<String, dynamic>.from(await remote.github(path) as Map));
      Future<Beside> beside(String room) async => Beside.fromJson(Map<String, dynamic>.from(await remote.github('/rooms/$room/github') as Map));
      Future<int> refused(String path, Map<String, dynamic> body) async {
        try {
          await remote.github(path, body);
          return 200;
        } on ApiError catch (err) {
          printOnFailure('$err');
          return err.status;
        }
      }

      // What would go there and what stays. Looking changes nothing.
      expect((await remote.room(shop)).github, isNull);
      final there = await first('/rooms/$shop/github/first');
      expect((there.me, there.name, there.commits, there.files > 0, there.bytes > 0), ('mira', 'shop', 0, true, true));
      expect(there.folder, endsWith('shop'));
      final stays = {for (final one in there.left) one.name: one.why};
      expect((stays['.env'], stays['keys/shop.pem'], stays['node_modules']), ('private', 'private', 'packages'));

      // A name that is taken, and then one that isn't. The same request twice makes it once.
      expect(await refused('/rooms/$shop/github/create', {'request': newId(), 'name': 'Night-Sky', 'about': '', 'public': false}), 409);
      expect(await refused('/rooms/$shop/github/create', {'request': 'short', 'name': 'corner-shop'}), 400);
      final request = newId();
      final what = {'request': request, 'name': 'corner shop', 'about': 'Sells things', 'public': false};
      final answers = await Future.wait([askPatiently(pc, '/rooms/$shop/github/create', what), askPatiently(pc, '/rooms/$shop/github/create', what)]);
      expect(answers.map((a) => (a as Map)['repo']), ['mira/corner-shop', 'mira/corner-shop']);
      expect((answers.first as Map)['problem'], isNull);
      expect((await remote.room(shop)).github, 'mira/corner-shop');
      var now = await beside(shop);
      expect((now.repo, now.followed, now.byHand, now.empty), ('mira/corner-shop', true, false, false));
      await pc.askProjects();
      expect(pc.projects.map((p) => p.repo), contains('mira/corner-shop'));

      // A room without a folder is connected to a project that isn't followed yet, and let go again.
      expect((await remote.room(talk)).github, isNull);
      expect(await remote.github('/rooms/$talk/github/connect', {'repo': 'https://github.com/mira/Night-Sky'}), {'repo': 'mira/Night-Sky'});
      expect((await remote.room(talk)).github, 'mira/Night-Sky');
      now = await beside(talk);
      expect((now.repo, now.followed, now.byHand, now.empty), ('mira/Night-Sky', true, true, false));
      await remote.github('/rooms/$talk/github/connect', {'repo': null});
      expect((await remote.room(talk)).github, isNull);
      expect(await refused('/rooms/$talk/github/connect', {}), 400);

      // Its new project starts on GitHub, and the room belongs to it by hand.
      expect((await first('/rooms/$talk/github/first')).folder, isNull);
      expect(
        await remote.github('/rooms/$talk/github/create', {'request': newId(), 'name': 'spring', 'about': '', 'public': true}),
        containsPair('repo', 'mira/spring'),
      );
      now = await beside(talk);
      expect((now.repo, now.byHand), ('mira/spring', true));

      // One without a room.
      final alone = await first('/github/first');
      expect((alone.me, alone.name, alone.folder), ('mira', '', null));
      expect(await remote.github('/github/create', {'request': newId(), 'name': 'tides', 'about': '', 'public': false}), containsPair('repo', 'mira/tides'));
      await pc.askProjects();
      expect(pc.projects.map((p) => p.repo), containsAll(['mira/corner-shop', 'mira/spring', 'mira/tides']));
      app.dispose();
    },
    skip: empty == null ? 'Set PHONE_CREATE to try a real PC app' : false,
    timeout: const Timeout(Duration(minutes: 2)),
  );
}
