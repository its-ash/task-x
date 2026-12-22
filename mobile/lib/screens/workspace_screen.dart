import 'package:flutter/material.dart';
import 'package:flutter_markdown/flutter_markdown.dart';
import '../models/relay_models.dart';
import '../services/relay_controller.dart';

class WorkspaceScreen extends StatefulWidget {
  const WorkspaceScreen({super.key, required this.controller, required this.initialSession});

  final RelayController controller;
  final WindowSession initialSession;

  @override
  State<WorkspaceScreen> createState() => _WorkspaceScreenState();
}

class _WorkspaceScreenState extends State<WorkspaceScreen> {
  final _inputCtrl = TextEditingController();
  final _scrollCtrl = ScrollController();

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_onUpdate);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onUpdate);
    widget.controller.unsubscribeWindow();
    _inputCtrl.dispose();
    _scrollCtrl.dispose();
    super.dispose();
  }

  void _onUpdate() {
    if (!mounted) return;
    setState(() {});
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_scrollCtrl.hasClients && _scrollCtrl.position.maxScrollExtent > 0) {
        _scrollCtrl.jumpTo(_scrollCtrl.position.maxScrollExtent);
      }
    });
  }

  void _send() {
    final text = _inputCtrl.text.trim();
    if (text.isEmpty) return;
    widget.controller.sendPrompt(text);
    _inputCtrl.clear();
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final cs = Theme.of(context).colorScheme;
    final session = c.sessions.where((s) => s.windowId == widget.initialSession.windowId).firstOrNull ?? widget.initialSession;

    return Scaffold(
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(session.workspaceName, style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
            Text(
              '${c.activeBusy ? 'Running' : 'Idle'}${c.activeModel.isNotEmpty ? ' · ${c.activeModel}' : ''}',
              style: TextStyle(fontSize: 12, color: cs.onSurfaceVariant),
            ),
          ],
        ),
        actions: [
          if (c.activeBusy)
            IconButton(
              tooltip: 'Stop task',
              icon: const Icon(Icons.stop_circle_rounded, color: Colors.redAccent),
              onPressed: c.cancelActive,
            ),
          IconButton(
            tooltip: 'New chat tab',
            icon: const Icon(Icons.add_comment_outlined),
            onPressed: session.readOnly ? null : c.newTab,
          ),
        ],
      ),
      body: SafeArea(
        child: Column(
          children: [
            if (c.activeTabs.length > 1)
              SizedBox(
                height: 44,
                child: ListView.separated(
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                  scrollDirection: Axis.horizontal,
                  itemCount: c.activeTabs.length,
                  separatorBuilder: (_, __) => const SizedBox(width: 8),
                  itemBuilder: (_, i) {
                    final t = c.activeTabs[i];
                    return ChoiceChip(
                      label: Text(t.title, overflow: TextOverflow.ellipsis),
                      selected: t.id == c.activeTabId || t.active,
                      onSelected: (_) => c.switchTab(t.id),
                    );
                  },
                ),
              ),
            Expanded(
              child: ListView.builder(
                controller: _scrollCtrl,
                padding: const EdgeInsets.all(14),
                itemCount: c.items.length,
                itemBuilder: (_, i) => _ChatItemBubble(item: c.items[i]),
              ),
            ),
            for (final a in c.pendingApprovals)
              _ApprovalBanner(
                card: a,
                readOnly: session.readOnly,
                onDecision: (d) => c.approve(a.callId, d),
              ),
            for (final q in c.pendingQuestions)
              _QuestionBanner(
                card: q,
                readOnly: session.readOnly,
                onAnswer: (ans, other) => c.answerQuestion(q.callId, ans, other: other),
              ),
            if (!session.readOnly)
              Container(
                padding: const EdgeInsets.fromLTRB(12, 8, 12, 12),
                decoration: BoxDecoration(
                  border: Border(top: BorderSide(color: cs.outlineVariant.withValues(alpha: 0.4))),
                ),
                child: Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: _inputCtrl,
                        minLines: 1,
                        maxLines: 4,
                        textInputAction: TextInputAction.send,
                        onSubmitted: (_) => _send(),
                        decoration: InputDecoration(
                          hintText: c.activeBusy ? 'Steer running agent…' : 'Send command to agent…',
                          border: OutlineInputBorder(borderRadius: BorderRadius.circular(24)),
                          contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
                        ),
                      ),
                    ),
                    const SizedBox(width: 8),
                    IconButton.filled(
                      onPressed: _send,
                      icon: Icon(c.activeBusy ? Icons.send_time_extension_rounded : Icons.arrow_upward_rounded),
                    ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _ChatItemBubble extends StatelessWidget {
  const _ChatItemBubble({required this.item});
  final ChatItem item;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    if (item.kind == 'user') {
      return Align(
        alignment: Alignment.centerRight,
        child: Container(
          margin: const EdgeInsets.symmetric(vertical: 6),
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
          constraints: const BoxConstraints(maxWidth: 320),
          decoration: BoxDecoration(
            color: cs.primaryContainer,
            borderRadius: BorderRadius.circular(16),
          ),
          child: Text(item.text, style: TextStyle(color: cs.onPrimaryContainer)),
        ),
      );
    }
    if (item.kind == 'assistant') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: MarkdownBody(data: item.text, selectable: true),
      );
    }
    if (item.kind == 'tool') {
      return Container(
        margin: const EdgeInsets.symmetric(vertical: 4),
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        decoration: BoxDecoration(
          color: cs.surfaceContainerHighest.withValues(alpha: 0.5),
          borderRadius: BorderRadius.circular(10),
        ),
        child: Row(
          children: [
            Icon(
              item.ok == false ? Icons.error_outline : Icons.build_outlined,
              size: 16,
              color: item.ok == false ? cs.error : cs.primary,
            ),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                '${item.tool ?? 'Tool'}${item.detail != null && item.detail!.isNotEmpty ? ' · ${item.detail}' : ''}',
                style: const TextStyle(fontSize: 13),
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
      );
    }
    if (item.kind == 'error') {
      return Container(
        margin: const EdgeInsets.symmetric(vertical: 6),
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: cs.errorContainer,
          borderRadius: BorderRadius.circular(12),
        ),
        child: Text(item.text, style: TextStyle(color: cs.onErrorContainer)),
      );
    }
    final label = [item.title, item.text, item.detail].where((s) => s != null && s.isNotEmpty).join(' · ');
    if (label.isEmpty) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Text(label, style: TextStyle(fontSize: 12, color: cs.onSurfaceVariant)),
    );
  }
}

class _ApprovalBanner extends StatelessWidget {
  const _ApprovalBanner({required this.card, required this.readOnly, required this.onDecision});
  final ApprovalCard card;
  final bool readOnly;
  final void Function(String decision) onDecision;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Container(
      margin: const EdgeInsets.fromLTRB(12, 6, 12, 6),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: cs.tertiaryContainer,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('Approve ${card.tool}', style: TextStyle(fontWeight: FontWeight.w700, color: cs.onTertiaryContainer)),
          if (card.detail.isNotEmpty) Text(card.detail, style: TextStyle(fontSize: 12, color: cs.onTertiaryContainer)),
          if (card.preview.isNotEmpty) ...[
            const SizedBox(height: 6),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(8),
              decoration: BoxDecoration(color: cs.surface.withValues(alpha: 0.7), borderRadius: BorderRadius.circular(8)),
              child: Text(card.preview, maxLines: 5, overflow: TextOverflow.ellipsis, style: const TextStyle(fontFamily: 'monospace', fontSize: 11)),
            ),
          ],
          if (!readOnly) ...[
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              children: [
                FilledButton(onPressed: () => onDecision('allow'), child: const Text('Allow')),
                FilledButton.tonal(onPressed: () => onDecision('allowSession'), child: const Text('Session')),
                OutlinedButton(onPressed: () => onDecision('deny'), child: const Text('Deny')),
              ],
            ),
          ],
        ],
      ),
    );
  }
}

class _QuestionBanner extends StatefulWidget {
  const _QuestionBanner({required this.card, required this.readOnly, required this.onAnswer});
  final QuestionCard card;
  final bool readOnly;
  final void Function(List<List<String>> answers, List<String>? other) onAnswer;

  @override
  State<_QuestionBanner> createState() => _QuestionBannerState();
}

class _QuestionBannerState extends State<_QuestionBanner> {
  final _replyCtrl = TextEditingController();

  @override
  void dispose() {
    _replyCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final first = widget.card.questions.isNotEmpty ? widget.card.questions.first : null;
    if (first == null) return const SizedBox.shrink();
    return Container(
      margin: const EdgeInsets.fromLTRB(12, 6, 12, 6),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: cs.secondaryContainer,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(first.question, style: TextStyle(fontWeight: FontWeight.w600, color: cs.onSecondaryContainer)),
          const SizedBox(height: 8),
          if (!widget.readOnly && first.options.isNotEmpty)
            Wrap(
              spacing: 8,
              runSpacing: 6,
              children: [
                for (final opt in first.options)
                  FilledButton.tonal(
                    onPressed: () => widget.onAnswer([[opt]], null),
                    child: Text(opt),
                  ),
              ],
            ),
          if (!widget.readOnly) ...[
            const SizedBox(height: 8),
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _replyCtrl,
                    decoration: const InputDecoration(hintText: 'Custom reply…', isDense: true, border: OutlineInputBorder()),
                  ),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: () {
                    final txt = _replyCtrl.text.trim();
                    if (txt.isNotEmpty) widget.onAnswer([[]], [txt]);
                  },
                  child: const Text('Reply'),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}
