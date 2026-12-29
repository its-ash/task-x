import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:mobile_scanner/mobile_scanner.dart';
import 'package:theme/theme.dart';
import '../services/relay_controller.dart';

class PairScreen extends StatefulWidget {
  const PairScreen({super.key, required this.controller});
  final RelayController controller;

  @override
  State<PairScreen> createState() => _PairScreenState();
}

class _PairScreenState extends State<PairScreen> {
  final _codeCtrl = TextEditingController();
  bool _submitting = false;
  String? _error;

  @override
  void dispose() {
    _codeCtrl.dispose();
    super.dispose();
  }

  Future<void> _submit({String? code}) async {
    if (_submitting) return;
    setState(() {
      _submitting = true;
      _error = null;
    });
    try {
      await widget.controller.pair(
        serverUrl: kDefaultRelayUrl,
        code: code ?? _codeCtrl.text,
      );
    } catch (e) {
      if (mounted) {
        setState(() => _error = e.toString().replaceFirst('Exception: ', ''));
      }
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  Future<void> _scanQr() async {
    final result = await Navigator.of(context).push<String>(
      MaterialPageRoute(builder: (_) => const _QrScannerPage()),
    );
    if (result == null || !mounted) return;
    try {
      final parsed = jsonDecode(result) as Map<String, dynamic>;
      final code = parsed['code']?.toString();
      if (code != null && code.isNotEmpty) {
        _codeCtrl.text = code;
        await _submit(code: code);
        return;
      }
    } catch (_) {
      // Fallback: treat raw text as pairing code.
    }
    _codeCtrl.text = result.trim();
    await _submit();
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    return UiScaffold(
      scrollable: true,
      maxWidth: 420,
      body: Padding(
        padding: const EdgeInsets.symmetric(vertical: UiSpace.xxl),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Center(
              child: Container(
                padding: const EdgeInsets.all(3),
                decoration: BoxDecoration(
                  borderRadius: UiRadius.all(UiRadius.lg),
                  border: Border.all(color: colors.borderStrong),
                ),
                child: ClipRRect(
                  borderRadius: UiRadius.all(13),
                  child: Image.asset('assets/logo.png', width: 64, height: 64),
                ),
              ),
            ),
            const UiGap(UiSpace.lg),
            Text(
              'task-x',
              textAlign: TextAlign.center,
              style: context.text.headlineMedium?.copyWith(color: colors.text),
            ),
            const UiGap(UiSpace.xs),
            Text(
              r'$ pair --vscode',
              textAlign: TextAlign.center,
              style: UiTypography.mono(fontSize: 13.5, color: colors.accent),
            ),
            const UiGap(UiSpace.md),
            Text(
              'Click "Pair Mobile" in the VS Code status bar and scan once. Every open VS Code window connects automatically.',
              textAlign: TextAlign.center,
              style: context.text.bodyMedium?.copyWith(color: colors.textMuted),
            ),
            const UiGap(UiSpace.xl),
            UiButton(
              'Scan QR Code',
              icon: Icons.qr_code_scanner_rounded,
              size: UiSize.lg,
              expand: true,
              onPressed: _submitting ? null : _scanQr,
            ),
            const UiGap(UiSpace.xl),
            const UiDivider(label: 'or enter code'),
            const UiGap(UiSpace.lg),
            UiTextField(
              controller: _codeCtrl,
              label: '6-character pairing code',
              hint: 'K7M9P2',
              maxLength: 6,
              size: UiSize.lg,
              textCapitalization: TextCapitalization.characters,
              textInputAction: TextInputAction.done,
              onSubmitted: (_) => _submit(),
            ),
            if (_error != null) ...[
              const UiGap(UiSpace.md),
              UiAlert(_error!, status: UiStatus.danger),
            ],
            const UiGap(UiSpace.lg),
            UiButton(
              'Connect',
              variant: UiButtonVariant.outline,
              size: UiSize.lg,
              expand: true,
              loading: _submitting,
              onPressed: _submitting ? null : () => _submit(),
            ),
          ],
        ),
      ),
    );
  }
}

class _QrScannerPage extends StatefulWidget {
  const _QrScannerPage();

  @override
  State<_QrScannerPage> createState() => _QrScannerPageState();
}

class _QrScannerPageState extends State<_QrScannerPage> {
  final MobileScannerController _scanner = MobileScannerController(
    detectionSpeed: DetectionSpeed.noDuplicates,
    formats: const [BarcodeFormat.qrCode],
  );
  bool _found = false;

  @override
  void dispose() {
    _scanner.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return UiScaffold(
      padding: EdgeInsets.zero,
      safeArea: false,
      appBar: UiAppBar(
        title: 'Scan QR Code',
        actions: [
          UiIconButton(
            Icons.flash_on_rounded,
            tooltip: 'Toggle flashlight',
            onPressed: () => _scanner.toggleTorch(),
          ),
        ],
      ),
      body: MobileScanner(
        controller: _scanner,
        onDetect: (capture) {
          if (_found) return;
          for (final b in capture.barcodes) {
            final v = b.rawValue;
            if (v != null && v.isNotEmpty) {
              _found = true;
              _scanner.stop();
              Navigator.of(context).pop(v);
              return;
            }
          }
        },
        errorBuilder: (context, error) {
          final msg = switch (error.errorCode) {
            MobileScannerErrorCode.permissionDenied => 'Camera permission denied. Enable camera in Settings or enter the 6-character code.',
            MobileScannerErrorCode.unsupported => 'Camera scanning is not supported on this device. Enter the 6-character code.',
            _ => 'Camera error (${error.errorDetails?.message ?? error.errorCode.name}). Retry or enter the 6-character code.',
          };
          return Center(
            child: Padding(
              padding: const EdgeInsets.all(UiSpace.xl),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  UiErrorState(
                    title: 'Camera unavailable',
                    message: msg,
                    icon: Icons.videocam_off_rounded,
                    onRetry: () => _scanner.start(),
                  ),
                  const UiGap(UiSpace.md),
                  UiButton(
                    'Enter Code',
                    variant: UiButtonVariant.outline,
                    onPressed: () => Navigator.of(context).pop(),
                  ),
                ],
              ),
            ),
          );
        },
      ),
    );
  }
}
