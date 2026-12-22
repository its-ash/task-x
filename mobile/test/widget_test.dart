import 'package:flutter_test/flutter_test.dart';
import 'package:task_x_mobile/models/relay_models.dart';

void main() {
  test('WindowSession parses relay payload', () {
    final s = WindowSession.fromJson({
      'windowId': 'win_1',
      'deviceId': 'mac_1',
      'machineName': 'MacBook',
      'workspaceName': 'agent',
      'busy': true,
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
    expect(s.tabs.length, 1);
  });
}
