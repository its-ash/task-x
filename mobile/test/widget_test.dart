import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:cortex_mobile/models/relay_models.dart';
import 'package:cortex_mobile/screens/markdown_screen.dart';
import 'package:cortex_mobile/services/update_service.dart';
import 'package:cortex_mobile/services/widget_service.dart';
import 'package:theme/theme.dart';

void main() {
  test(
    'Document paths survive chat caching and Markdown references are recognized',
    () {
      final item = ChatItem.fromJson({
        'kind': 'file',
        'path': 'docs/Release Notes.md',
        'added': 12,
        'removed': 3,
      });
      final roundTrip = ChatItem.fromJson(item.toJson());
      expect(roundTrip.detail, 'docs/Release Notes.md');
      expect(roundTrip.added, 12);
      expect(roundTrip.removed, 3);
      expect(isMarkdown('docs/Release%20Notes.md#intro'), isTrue);
      expect(markdownMentions('Check `README.md` and notes.md. Also `docs/Release Notes.markdown`.'), [
        'README.md',
        'notes.md',
        'docs/Release Notes.markdown',
      ]);
    },
  );

  testWidgets('Workspace Markdown opens with selectable content in dark UiApp', (
    tester,
  ) async {
    final controller = UiThemeController(mode: ThemeMode.dark);
    await tester.pumpWidget(
      UiApp(
        controller: controller,
        themeMode: ThemeMode.dark,
        home: MarkdownScreen(
          path: 'docs/test.md',
          document: Future.value('# Title\n\nHello'),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('test.md'), findsOneWidget);
    expect(find.text('Hello', findRichText: true), findsWidgets);
    final ctx = tester.element(find.byType(MarkdownScreen));
    expect(Theme.of(ctx).brightness, Brightness.dark);
  });

  test('WindowSession parses live desktop prompt, response, active tool, and limits', () {
    final s = WindowSession.fromJson({
      'windowId': 'win_1',
      'deviceId': 'mac_1',
      'machineName': 'MacBook',
      'workspaceName': 'agent',
      'busy': true,
      'runningSubagents': 2,
      'runningProcs': 1,
      'pendingApprovals': 1,
      'pendingQuestions': 0,
      'lastPrompt': 'Fix rate limiting in relay',
      'lastResponse': 'Updated X-Real-IP extraction.',
      'activeTool': 'run_command · cargo test',
      'usageLimits': [
        {
          'label': 'Claude Code',
          'limit': {
            'fiveHour': {'label': '5-hour', 'remainingPct': 82, 'reset': '2h 10m'},
            'weekly': {'label': 'Weekly', 'remainingPct': 65, 'reset': '4d'},
          },
        },
        {
          'label': 'Antigravity',
          'limit': {
            'fiveHour': {'label': '5-hour', 'remainingPct': 18, 'reset': '45m'},
          },
        },
      ],
      'tabs': [
        {'id': 't1', 'title': 'Main', 'status': 'running', 'active': true},
      ],
      'updatedAt': 123,
      'readOnly': false,
    });
    expect(s.workspaceName, 'agent');
    expect(s.busy, isTrue);
    expect(s.lastPrompt, 'Fix rate limiting in relay');
    expect(s.lastResponse, 'Updated X-Real-IP extraction.');
    expect(s.activeTool, 'run_command · cargo test');
    expect(s.needsAttention, isTrue);

    final limits = extractRemainingLimits([s]);
    expect(limits.length, 3);
    // Primary 5-hour windows come before weekly windows
    expect(limits[0].shortLabel, 'Gemini · 5h');
    expect(limits[0].remainingPct, 18);
    expect(limits[1].shortLabel, 'Claude · 5h');
    expect(limits[1].remainingPct, 82);
    expect(limits[2].shortLabel, 'Claude · 7d');

    final payload = WidgetService.buildWidgetPayload(
      connected: true,
      sessions: [s],
      now: DateTime(2027, 1, 2, 13, 5),
    );
    expect(payload['connected'], isTrue);
    expect(payload['runningTasks'], 1);
    expect(payload['runningProcs'], 1);
    expect(payload['pendingAttention'], 1);
    expect(payload['activeWindowId'], 'win_1');
    expect(payload['headline'], contains('~/agent'));
    expect(payload['subline'], '› run_command · cargo test');
    expect(payload['updatedLabel'], '13:05');
    expect((payload['limits'] as List).length, 3);
  });

  test('UpdateService version comparison and manifest validation work accurately', () {
    expect(compareSemver('1.5.0', '1.4.0'), greaterThan(0));
    expect(compareSemver('v1.5.0', '1.5.0'), 0);
    expect(compareSemver('1.4.9', '1.10.0'), lessThan(0));

    const current = AppVersion(version: '1.4.0', buildNumber: 5);
    final newer = UpdateRelease.fromJson({
      'version': '1.5.0',
      'buildNumber': 6,
      'apkUrl': 'https://cortex.itsash.in/downloads/cortex-mobile.apk',
      'notes': 'Auto update support',
    });
    expect(newer, isNotNull);
    expect(isUpdateAvailable(current, newer!), isTrue);

    final same = UpdateRelease.fromJson({
      'version': '1.4.0',
      'buildNumber': 5,
      'apkUrl': 'https://cortex.itsash.in/downloads/cortex-mobile.apk',
    });
    expect(isUpdateAvailable(current, same!), isFalse);

    final insecure = UpdateRelease.fromJson({
      'version': '2.0.0',
      'buildNumber': 99,
      'apkUrl': 'http://evil.example.com/app.apk',
    });
    expect(insecure, isNull);
    expect(isSafeUpdateUrl('https://cortex.itsash.in/downloads/cortex-mobile.apk'), isTrue);
    expect(isSafeUpdateUrl('http://127.0.0.1:9790/downloads/cortex-mobile.apk'), isTrue);
    expect(isSafeUpdateUrl('http://cortex.itsash.in/downloads/cortex-mobile.apk'), isFalse);
  });
}
