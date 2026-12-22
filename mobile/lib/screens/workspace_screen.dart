import 'package:flutter/material.dart';
import 'package:flutter_markdown/flutter_markdown.dart';
import '../main.dart';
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
    final session = c.sessions.where((s) => s.windowId == widget.initialSession.windowId).firstOrNull ?? widget.initialSession;

    return Scaffold(
      backgroundColor: TermColors.bg,
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('~/${session.workspaceName}', style: const TextStyle(fontFamily: 'monospace', fontSize: 15, fontWeight: FontWeight.w700)),
            Text(
              '${c.activeBusy ? 'running' : 'idle'}${c.activeModel.isNotEmpty ? ' · ${c.activeModel}' : ''}',
              style: TextStyle(fontFamily: 'monospace', fontSize: 11.5, color: c.activeBusy ? TermColors.cyan : TermColors.muted),
            ),
          ],
        ),
        actions: [
          if (c.activeBusy)
            IconButton(
              tooltip: 'Stop task',
              icon: const Icon(Icons.stop_circle_rounded, color: TermColors.red),
              onPressed: c.cancelActive,
            ),
          IconButton(
            tooltip: 'New chat tab',
            icon: const Icon(Icons.add_box_outlined),
            onPressed: session.readOnly ? null : c.newTab,
          ),
        ],
      ),
      body: SafeArea(
        child: Column(
          children: [
            if (c.activeTabs.length > 1)
              Container(
                height: 46,
                decoration: const BoxDecoration(
                  color: TermColors.surface,
                  border: Border(bottom: BorderSide(color: TermColors.border)),
                ),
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
              child: c.items.isEmpty
                  ? const Center(
                      child: Text(
                        r'$ ready for prompt_',
                        style: TextStyle(fontFamily: 'monospace', color: TermColors.muted, fontSize: 14),
                      ),
                    )
                  : ListView.builder(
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
                padding: const EdgeInsets.fromLTRB(12, 10, 12, 12),
                decoration: const BoxDecoration(
                  color: TermColors.surface,
                  border: Border(top: BorderSide(color: TermColors.border)),
                ),
                child: Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: _inputCtrl,
                        minLines: 1,
                        maxLines: 4,
                        style: const TextStyle(fontFamily: 'monospace', fontSize: 14, color: TermColors.fg),
                        textInputAction: TextInputAction.send,
                        onSubmitted: (_) => _send(),
                        decoration: InputDecoration(
                          prefixText: '> ',
                          prefixStyle: const TextStyle(fontFamily: 'monospace', color: TermColors.green, fontWeight: FontWeight.w700),
                          hintText: c.activeBusy ? 'steer running agent…' : 'enter command…',
                          contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                        ),
                      ),
                    ),
                    const SizedBox(width: 8),
                    IconButton.filled(
                      onPressed: _send,
                      style: IconButton.styleFrom(
                        backgroundColor: TermColors.green,
                        foregroundColor: const Color(0xFF041208),
                      ),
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
    if (item.kind == 'user') {
      return Container(
        margin: const EdgeInsets.symmetric(vertical: 6),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
        decoration: BoxDecoration(
          color: TermColors.card,
          borderRadius: BorderRadius.circular(10),
          border: Border.all(color: TermColors.borderStrong),
        ),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(r'$ ', style: TextStyle(fontFamily: 'monospace', color: TermColors.green, fontWeight: FontWeight.w700)),
            Expanded(
              child: Text(item.text, style: const TextStyle(color: TermColors.fg, fontSize: 14.5)),
            ),
          ],
        ),
      );
    }
    if (item.kind == 'assistant') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6, horizontal: 2),
        child: MarkdownBody(
          data: item.text,
          selectable: true,
          styleSheet: MarkdownStyleSheet.fromTheme(Theme.of(context)).copyWith(
            p: const TextStyle(color: TermColors.fg, fontSize: 14.5, height: 1.55),
            code: const TextStyle(
              fontFamily: 'monospace',
              fontSize: 12.5,
              color: TermColors.cyan,
              backgroundColor: TermColors.card,
            ),
            codeblockDecoration: BoxDecoration(
              color: TermColors.card,
              borderRadius: BorderRadius.circular(8),
              border: Border.all(color: TermColors.border),
            ),
          ),
        ),
      );
    }
    if (item.kind == 'tool') {
      return Container(
        margin: const EdgeInsets.symmetric(vertical: 3),
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
        decoration: BoxDecoration(
          color: TermColors.surface,
          borderRadius: BorderRadius.circular(8),
          border: Border.all(color: TermColors.border),
        ),
        child: Row(
          children: [
            Text(
              item.ok == false ? '✕' : '›',
              style: TextStyle(
                fontFamily: 'monospace',
                fontWeight: FontWeight.w700,
                color: item.ok == false ? TermColors.red : TermColors.cyan,
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                '${item.tool ?? 'tool'}${item.detail != null && item.detail!.isNotEmpty ? '  ${item.detail}' : ''}',
                style: const TextStyle(fontFamily: 'monospace', fontSize: 12.5, color: TermColors.muted),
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
          color: const Color(0xFF220A0C),
          borderRadius: BorderRadius.circular(10),
          border: Border.all(color: TermColors.red.withValues(alpha: 0.5)),
        ),
        child: Text(item.text, style: const TextStyle(fontFamily: 'monospace', color: TermColors.red, fontSize: 13)),
      );
    }
    final label = [item.title, item.text, item.detail].where((s) => s != null && s.isNotEmpty).join(' · ');
    if (label.isEmpty) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Text('// $label', style: const TextStyle(fontFamily: 'monospace', fontSize: 12, color: TermColors.muted)),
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
    return Container(
      margin: const EdgeInsets.fromLTRB(12, 6, 12, 6),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: TermColors.card,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: TermColors.amber.withValues(alpha: 0.6)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('[APPROVE] ${card.tool}', style: const TextStyle(fontFamily: 'monospace', fontWeight: FontWeight.w700, color: TermColors.amber)),
          if (card.detail.isNotEmpty) Text(card.detail, style: const TextStyle(fontFamily: 'monospace', fontSize: 12, color: TermColors.muted)),
          if (card.preview.isNotEmpty) ...[
            const SizedBox(height: 8),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(8),
              decoration: BoxDecoration(
                color: TermColors.bg,
                borderRadius: BorderRadius.circular(8),
                border: Border.all(color: TermColors.border),
              ),
              child: Text(card.preview, maxLines: 5, overflow: TextOverflow.ellipsis, style: const TextStyle(fontFamily: 'monospace', fontSize: 11.5, color: TermColors.fg)),
            ),
          ],
          if (!readOnly) ...[
            const SizedBox(height: 10),
            Wrap(
              spacing: 8,
              children: [
                FilledButton(onPressed: () => onDecision('allow'), child: const Text('Allow')),
                OutlinedButton(onPressed: () => onDecision('allowSession'), child: const Text('Session')),
                OutlinedButton(
                  style: OutlinedButton.styleFrom(foregroundColor: TermColors.red, side: BorderSide(color: TermColors.red.withValues(alpha: 0.5))),
                  onPressed: () => onDecision('deny'),
                  child: const Text('Deny'),
                ),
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
    final first = widget.card.questions.isNotEmpty ? widget.card.questions.first : null;
    if (first == null) return const SizedBox.shrink();
    return Container(
      margin: const EdgeInsets.fromLTRB(12, 6, 12, 6),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: TermColors.card,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: TermColors.cyan.withValues(alpha: 0.6)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('[INPUT] ${first.question}', style: const TextStyle(fontFamily: 'monospace', fontWeight: FontWeight.w600, color: TermColors.cyan)),
          const SizedBox(height: 8),
          if (!widget.readOnly && first.options.isNotEmpty)
            Wrap(
              spacing: 8,
              runSpacing: 6,
              children: [
                for (final opt in first.options)
                  OutlinedButton(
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
                    style: const TextStyle(fontFamily: 'monospace', fontSize: 13.5),
                    decoration: const InputDecoration(hintText: 'reply…', isDense: true),
                  ),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: () {
                    final txt = _replyCtrl.text.trim();
                    if (txt.isNotEmpty) widget.onAnswer([[]], [txt]);
                  },
                  child: const Text('Send'),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}
