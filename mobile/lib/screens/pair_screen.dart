import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:mobile_scanner/mobile_scanner.dart';
import '../main.dart';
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
      // Fallback: treat raw text as pairing code
    }
    _codeCtrl.text = result.trim();
    await _submit();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: TermColors.bg,
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(24),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 420),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Center(
                    child: Container(
                      padding: const EdgeInsets.all(3),
                      decoration: BoxDecoration(
                        borderRadius: BorderRadius.circular(18),
                        border: Border.all(color: TermColors.borderStrong),
                      ),
                      child: ClipRRect(
                        borderRadius: BorderRadius.circular(14),
                        child: Image.asset('assets/logo.png', width: 64, height: 64),
                      ),
                    ),
                  ),
                  const SizedBox(height: 20),
                  const Text(
                    'task-x',
                    textAlign: TextAlign.center,
                    style: TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 26,
                      fontWeight: FontWeight.w700,
                      letterSpacing: -0.5,
                      color: TermColors.fg,
                    ),
                  ),
                  const SizedBox(height: 6),
                  const Text(
                    r'$ pair --vscode',
                    textAlign: TextAlign.center,
                    style: TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 13.5,
                      color: TermColors.green,
                    ),
                  ),
                  const SizedBox(height: 12),
                  const Text(
                    'Click "Pair Mobile" in the VS Code status bar and scan once. Every open VS Code window connects automatically.',
                    textAlign: TextAlign.center,
                    style: TextStyle(color: TermColors.muted, fontSize: 14, height: 1.5),
                  ),
                  const SizedBox(height: 28),
                  FilledButton.icon(
                    onPressed: _submitting ? null : _scanQr,
                    icon: const Icon(Icons.qr_code_scanner_rounded),
                    label: const Text('Scan QR Code'),
                    style: FilledButton.styleFrom(minimumSize: const Size.fromHeight(52)),
                  ),
                  const SizedBox(height: 24),
                  const Row(
                    children: [
                      Expanded(child: Divider()),
                      Padding(
                        padding: EdgeInsets.symmetric(horizontal: 12),
                        child: Text('OR ENTER CODE', style: TextStyle(fontFamily: 'monospace', color: TermColors.muted, fontSize: 11, letterSpacing: 1.2)),
                      ),
                      Expanded(child: Divider()),
                    ],
                  ),
                  const SizedBox(height: 20),
                  TextField(
                    controller: _codeCtrl,
                    textCapitalization: TextCapitalization.characters,
                    maxLength: 6,
                    textAlign: TextAlign.center,
                    style: const TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 22,
                      letterSpacing: 8,
                      fontWeight: FontWeight.w700,
                      color: TermColors.fg,
                    ),
                    decoration: const InputDecoration(
                      hintText: 'K7M9P2',
                      counterText: '',
                    ),
                  ),
                  if (_error != null) ...[
                    const SizedBox(height: 12),
                    Text(_error!, style: const TextStyle(color: TermColors.red, fontFamily: 'monospace', fontSize: 13), textAlign: TextAlign.center),
                  ],
                  const SizedBox(height: 16),
                  OutlinedButton(
                    onPressed: _submitting ? null : () => _submit(),
                    style: OutlinedButton.styleFrom(minimumSize: const Size.fromHeight(48)),
                    child: _submitting
                        ? const SizedBox(height: 18, width: 18, child: CircularProgressIndicator(strokeWidth: 2))
                        : const Text('Connect', style: TextStyle(fontFamily: 'monospace', fontWeight: FontWeight.w600)),
                  ),
                ],
              ),
            ),
          ),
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
    return Scaffold(
      backgroundColor: TermColors.bg,
      appBar: AppBar(
        title: const Text('scan_qr', style: TextStyle(fontFamily: 'monospace', fontSize: 16)),
        actions: [
          IconButton(
            tooltip: 'Toggle flashlight',
            icon: const Icon(Icons.flash_on_rounded),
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
              padding: const EdgeInsets.all(24),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  const Icon(Icons.videocam_off_rounded, size: 48, color: TermColors.red),
                  const SizedBox(height: 16),
                  Text(msg, textAlign: TextAlign.center, style: const TextStyle(color: TermColors.muted)),
                  const SizedBox(height: 20),
                  Wrap(
                    spacing: 12,
                    children: [
                      FilledButton(
                        onPressed: () => _scanner.start(),
                        child: const Text('Retry'),
                      ),
                      OutlinedButton(
                        onPressed: () => Navigator.of(context).pop(),
                        child: const Text('Enter Code'),
                      ),
                    ],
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
