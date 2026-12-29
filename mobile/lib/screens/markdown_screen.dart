import 'package:flutter/material.dart';
import 'package:flutter_markdown/flutter_markdown.dart';
import 'package:theme/theme.dart';
import '../services/relay_controller.dart';

bool isMarkdown(String path) =>
    RegExp(r'\.(md|markdown)([?#].*)?$', caseSensitive: false).hasMatch(path);

Iterable<String> markdownMentions(String text) sync* {
  final seen = <String>{};
  final pattern = RegExp(
    r'`([^`\n]+\.(?:md|markdown))`|(?:^|\s)([^\s`<>()[\]]+\.(?:md|markdown))(?=[.,:;!?`\s]|$)',
    caseSensitive: false,
  );
  for (final match in pattern.allMatches(text)) {
    final name = match[1] ?? match[2]!;
    if (!name.contains('://') && seen.add(name)) yield name;
  }
}

void openMarkdown(
  BuildContext context,
  RelayController controller,
  String path,
) {
  if (!isMarkdown(path)) return;
  final request = controller.openMarkdown(path);
  request.ignore();
  Navigator.of(context).push(
    MaterialPageRoute<void>(
      builder: (_) => MarkdownScreen(path: path, document: request),
    ),
  );
}

class MarkdownScreen extends StatelessWidget {
  const MarkdownScreen({super.key, required this.path, required this.document});
  final String path;
  final Future<String> document;

  @override
  Widget build(BuildContext context) => UiScaffold(
    padding: EdgeInsets.zero,
    appBar: UiAppBar(title: path.split('/').last),
    body: FutureBuilder<String>(
      future: document,
      builder: (context, snapshot) {
        if (snapshot.hasError) {
          return UiErrorState(
            message: snapshot.error.toString().replaceFirst('Exception: ', ''),
          );
        }
        if (!snapshot.hasData) {
          return const Center(child: UiSpinner(size: 28));
        }
        if (snapshot.data!.isEmpty) {
          return const UiEmptyState(
            title: 'Empty document',
            message: 'This file is empty.',
            icon: Icons.description_outlined,
          );
        }
        return Markdown(
          data: snapshot.data!,
          selectable: true,
          sizedImageBuilder: (_) =>
              const Icon(Icons.image_not_supported_outlined),
        );
      },
    ),
  );
}
