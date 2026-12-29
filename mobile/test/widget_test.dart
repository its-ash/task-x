import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:task_x_mobile/models/relay_models.dart';
import 'package:task_x_mobile/screens/markdown_screen.dart';
import 'package:theme/theme.dart';

void main() {
  test(
    'Document paths survive chat caching and Markdown references are recognized',
    () {
      final item = ChatItem.fromJson({
        'kind': 'file',
        'path': 'docs/Release Notes.md',
      });
      expect(ChatItem.fromJson(item.toJson()).detail, 'docs/Release Notes.md');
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

  test('WindowSession parses relay payload', () {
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
      'tabs': [
        {'id': 't1', 'title': 'Main', 'status': 'running', 'active': true},
      ],
      'updatedAt': 123,
      'readOnly': false,
    });
    expect(s.workspaceName, 'agent');
    expect(s.busy, isTrue);
    expect(s.subagents, 2);
    expect(s.processes, 1);
    expect(s.tabs.length, 1);
  });
}
