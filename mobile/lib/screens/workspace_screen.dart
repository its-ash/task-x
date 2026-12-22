import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter_markdown/flutter_markdown.dart';
import 'package:image_picker/image_picker.dart';
import '../main.dart';
import '../models/relay_models.dart';
import '../services/relay_controller.dart';
import 'workspace_sheets.dart';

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
  final _picker = ImagePicker();
  final List<AttachedImage> _attached = [];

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
    if (text.isEmpty && _attached.isEmpty) return;
    widget.controller.sendPrompt(text, images: List.of(_attached));
    _inputCtrl.clear();
    setState(() => _attached.clear());
  }

  Future<void> _pickImage() async {
    if (_attached.length >= 4) return;
    final picked = await _picker.pickImage(source: ImageSource.gallery, maxWidth: 1600, imageQuality: 82);
    if (picked == null) return;
    final bytes = await picked.readAsBytes();
    final lower = picked.name.toLowerCase();
    final mediaType = lower.endsWith('.png')
        ? 'image/png'
        : lower.endsWith('.webp')
            ? 'image/webp'
            : lower.endsWith('.gif')
                ? 'image/gif'
                : 'image/jpeg';
    if (!mounted) return;
    setState(() {
      _attached.add(AttachedImage(mediaType: mediaType, data: base64Encode(bytes), name: picked.name));
    });
  }

  void _openModelPicker(bool readOnly) {
    if (readOnly || widget.controller.activeBusy || widget.controller.viewingCached) return;
    widget.controller.requestModels();
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (_) => ModelPickerSheet(controller: widget.controller),
    );
  }

  void _openControls(bool readOnly) {
    if (readOnly || widget.controller.viewingCached) return;
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (_) => ControlsSheet(
        controller: widget.controller,
        onInsertSkill: (skill) {
          _inputCtrl.text = '$skill${_inputCtrl.text}';
          _inputCtrl.selection = TextSelection.fromPosition(TextPosition(offset: _inputCtrl.text.length));
        },
      ),
    );
  }

  void _openChanges() {
    if (widget.controller.viewingCached) return;
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (_) => ChangesSheet(controller: widget.controller),
    );
  }

  void _openTerminals() {
    if (widget.controller.viewingCached) return;
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (_) => TerminalsPortsSheet(controller: widget.controller),
    );
  }

  void _openToolOutput(ChatItem item) {
    final id = item.id;
    if (id == null || id.isEmpty || widget.controller.viewingCached) return;
    widget.controller.requestToolOutput(id);
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (_) => _ToolOutputSheet(controller: widget.controller, id: id, title: item.tool ?? 'tool'),
    );
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final session = c.sessions.where((s) => s.windowId == widget.initialSession.windowId).firstOrNull ?? widget.initialSession;
    final readOnly = session.readOnly || c.viewingCached;

    return Scaffold(
      backgroundColor: TermColors.bg,
      appBar: AppBar(
        title: GestureDetector(
          onTap: () => _openModelPicker(readOnly),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('~/${session.workspaceName}', style: const TextStyle(fontFamily: 'monospace', fontSize: 15, fontWeight: FontWeight.w700)),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Flexible(
                    child: Text(
                      c.viewingCached
                          ? 'cached (read-only)'
                          : '${c.activeBusy ? 'running' : 'idle'}${c.activeModel.isNotEmpty ? ' · ${c.activeModel}' : ''}${c.activeAgent != null ? ' · @${c.activeAgent}' : ''}',
                      style: TextStyle(fontFamily: 'monospace', fontSize: 11.5, color: c.activeBusy ? TermColors.cyan : TermColors.green),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  if (!readOnly && !c.activeBusy)
                    const Icon(Icons.expand_more_rounded, size: 15, color: TermColors.green),
                ],
              ),
            ],
          ),
        ),
        actions: [
          if (!c.viewingCached) ...[
            IconButton(
              tooltip: 'Changes & Diffs',
              icon: Badge(
                isLabelVisible: c.changedFiles.isNotEmpty,
                backgroundColor: TermColors.amber,
                textColor: const Color(0xFF1E1400),
                label: Text('${c.changedFiles.length}'),
                child: const Icon(Icons.difference_outlined, size: 20),
              ),
              onPressed: _openChanges,
            ),
            IconButton(
              tooltip: 'Terminals & Ports',
              icon: const Icon(Icons.terminal_rounded, size: 20),
              onPressed: _openTerminals,
            ),
            if (!readOnly)
              IconButton(
                tooltip: 'Controls, Agents & Skills',
                icon: const Icon(Icons.tune_rounded, size: 20),
                onPressed: () => _openControls(readOnly),
              ),
            if (c.activeBusy)
              IconButton(
                tooltip: 'Stop task',
                icon: const Icon(Icons.stop_circle_rounded, color: TermColors.red),
                onPressed: c.cancelActive,
              ),
            if (!readOnly)
              IconButton(
                tooltip: 'New chat tab',
                icon: const Icon(Icons.add_box_outlined, size: 20),
                onPressed: c.newTab,
              ),
          ],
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
                      itemBuilder: (_, i) => _ChatItemBubble(
                        item: c.items[i],
                        onTapTool: () => _openToolOutput(c.items[i]),
                        onStopSubagent: (tid) => c.stopSubagent(tid),
                      ),
                    ),
            ),
            for (final a in c.pendingApprovals)
              _ApprovalBanner(
                card: a,
                readOnly: readOnly,
                onDecision: (d) => c.approve(a.callId, d),
              ),
            for (final q in c.pendingQuestions)
              _QuestionBanner(
                card: q,
                readOnly: readOnly,
                onAnswer: (ans, other) => c.answerQuestion(q.callId, ans, other: other),
              ),
            if (!readOnly)
              Container(
                padding: const EdgeInsets.fromLTRB(10, 8, 10, 12),
                decoration: const BoxDecoration(
                  color: TermColors.surface,
                  border: Border(top: BorderSide(color: TermColors.border)),
                ),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (_attached.isNotEmpty)
                      SizedBox(
                        height: 40,
                        child: ListView.separated(
                          scrollDirection: Axis.horizontal,
                          padding: const EdgeInsets.only(bottom: 6),
                          itemCount: _attached.length,
                          separatorBuilder: (_, __) => const SizedBox(width: 6),
                          itemBuilder: (_, i) => InputChip(
                            avatar: const Icon(Icons.image_outlined, size: 15, color: TermColors.cyan),
                            label: Text(_attached[i].name, style: const TextStyle(fontFamily: 'monospace', fontSize: 11.5)),
                            onDeleted: () => setState(() => _attached.removeAt(i)),
                          ),
                        ),
                      ),
                    Row(
                      children: [
                        IconButton(
                          tooltip: 'Attach image',
                          icon: const Icon(Icons.add_photo_alternate_outlined, color: TermColors.muted),
                          onPressed: _pickImage,
                        ),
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
                              contentPadding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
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
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _ToolOutputSheet extends StatefulWidget {
  const _ToolOutputSheet({required this.controller, required this.id, required this.title});
  final RelayController controller;
  final String id;
  final String title;

  @override
  State<_ToolOutputSheet> createState() => _ToolOutputSheetState();
}

class _ToolOutputSheetState extends State<_ToolOutputSheet> {
  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_refresh);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_refresh);
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final text = widget.controller.toolOutputs[widget.id];
    return DraggableScrollableSheet(
      expand: false,
      initialChildSize: 0.7,
      minChildSize: 0.4,
      maxChildSize: 0.94,
      builder: (_, scrollCtrl) => Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 10),
            child: Text('› ${widget.title}', style: const TextStyle(fontFamily: 'monospace', fontSize: 14, fontWeight: FontWeight.w700, color: TermColors.cyan)),
          ),
          const Divider(height: 1),
          Expanded(
            child: SingleChildScrollView(
              controller: scrollCtrl,
              padding: const EdgeInsets.all(14),
              child: SelectableText(
                text ?? 'loading tool output…',
                style: const TextStyle(fontFamily: 'monospace', fontSize: 12, color: TermColors.fg),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _ChatItemBubble extends StatelessWidget {
  const _ChatItemBubble({
    required this.item,
    required this.onTapTool,
    required this.onStopSubagent,
  });
  final ChatItem item;
  final VoidCallback onTapTool;
  final void Function(String taskId) onStopSubagent;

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
      return InkWell(
        onTap: item.id != null ? onTapTool : null,
        borderRadius: BorderRadius.circular(8),
        child: Container(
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
              if (item.id != null)
                const Icon(Icons.open_in_full_rounded, size: 13, color: TermColors.muted),
            ],
          ),
        ),
      );
    }
    if (item.kind == 'lane') {
      final running = item.status == 'running';
      return Container(
        margin: const EdgeInsets.symmetric(vertical: 5),
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: TermColors.card,
          borderRadius: BorderRadius.circular(10),
          border: Border.all(color: running ? TermColors.cyan : TermColors.border),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Text(
                  '[SUBAGENT] ${item.agent ?? item.role ?? 'worker'}',
                  style: TextStyle(fontFamily: 'monospace', fontSize: 12.5, fontWeight: FontWeight.w700, color: running ? TermColors.cyan : TermColors.green),
                ),
                const Spacer(),
                Text((item.status ?? 'done').toUpperCase(), style: const TextStyle(fontFamily: 'monospace', fontSize: 11, color: TermColors.muted)),
                if (running && item.taskId != null)
                  IconButton(
                    padding: EdgeInsets.zero,
                    constraints: const BoxConstraints(minWidth: 28, minHeight: 28),
                    icon: const Icon(Icons.stop_circle_outlined, size: 18, color: TermColors.red),
                    onPressed: () => onStopSubagent(item.taskId!),
                  ),
              ],
            ),
            if (item.steps.isNotEmpty) ...[
              const SizedBox(height: 6),
              for (final st in item.steps.take(4))
                Text('  › $st', maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontFamily: 'monospace', fontSize: 11.5, color: TermColors.muted)),
            ],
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
