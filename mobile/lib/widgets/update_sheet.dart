import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:theme/theme.dart';

import '../services/update_service.dart';

Future<void> showUpdateSheet(BuildContext context, UpdateService service) async {
  final release = service.availableUpdate;
  if (release == null) return;
  service.markAutoPrompted(release);

  await UiSheet.show<void>(
    context,
    title: 'Update available',
    subtitle: '${service.currentVersion.display} → ${release.display}',
    child: _UpdateSheetBody(service: service, release: release),
  );
}

class _UpdateSheetBody extends StatefulWidget {
  const _UpdateSheetBody({required this.service, required this.release});

  final UpdateService service;
  final UpdateRelease release;

  @override
  State<_UpdateSheetBody> createState() => _UpdateSheetBodyState();
}

class _UpdateSheetBodyState extends State<_UpdateSheetBody> {
  UpdateService get service => widget.service;

  @override
  void initState() {
    super.initState();
    service.addListener(_refresh);
  }

  @override
  void dispose() {
    service.removeListener(_refresh);
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  String _fmtMb(int bytes) => '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final release = widget.release;

    return Padding(
      padding: const EdgeInsets.only(bottom: UiSpace.md),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          UiCard(
            padding: const EdgeInsets.all(UiSpace.md),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Icon(Icons.system_update_rounded, size: 20, color: colors.accent),
                    const UiGap(UiSpace.sm),
                    Expanded(
                      child: Text(
                        'Cortex ${release.display} (build ${release.buildNumber})',
                        style: context.text.titleSmall,
                      ),
                    ),
                    const UiStatusPill('NEW', status: UiStatus.success),
                  ],
                ),
                if (release.notes.isNotEmpty) ...[
                  const UiGap(UiSpace.sm),
                  Text(
                    release.notes,
                    style: context.text.bodySmall?.copyWith(color: colors.textMuted, height: 1.45),
                  ),
                ],
              ],
            ),
          ),
          if (service.downloading) ...[
            const UiGap(UiSpace.md),
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                Text(
                  service.totalBytes > 0
                      ? 'Downloading ${_fmtMb(service.downloadedBytes)} / ${_fmtMb(service.totalBytes)}'
                      : 'Downloading update…',
                  style: context.text.labelSmall?.copyWith(color: colors.textMuted),
                ),
                if (service.downloadProgress != null)
                  Text(
                    '${(service.downloadProgress! * 100).round()}%',
                    style: context.text.labelSmall?.copyWith(
                      color: colors.accent,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
              ],
            ),
            const UiGap(UiSpace.xs),
            ClipRRect(
              borderRadius: UiRadius.all(6),
              child: LinearProgressIndicator(
                value: service.downloadProgress,
                minHeight: 7,
                backgroundColor: colors.border,
                valueColor: AlwaysStoppedAnimation<Color>(colors.accent),
              ),
            ),
          ],
          if (service.awaitingPermission) ...[
            const UiGap(UiSpace.md),
            UiCard(
              selected: true,
              padding: const EdgeInsets.all(UiSpace.sm),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Icon(Icons.security_rounded, size: 18, color: colors.warning),
                      const UiGap(UiSpace.xs),
                      Expanded(
                        child: Text(
                          'Allow "Install unknown apps" for Cortex',
                          style: context.text.labelMedium?.copyWith(color: colors.text),
                        ),
                      ),
                    ],
                  ),
                  const UiGap(UiSpace.xs),
                  Text(
                    'Android requires one-time permission to install updates downloaded in-app. Enable it, then return here to finish installing.',
                    style: context.text.bodySmall?.copyWith(color: colors.textMuted),
                  ),
                  const UiGap(UiSpace.sm),
                  Row(
                    children: [
                      Expanded(
                        child: UiButton(
                          'Open Settings',
                          variant: UiButtonVariant.primary,
                          size: UiSize.sm,
                          onPressed: () {
                            HapticFeedback.lightImpact();
                            service.openPermissionSettings();
                          },
                        ),
                      ),
                      const UiGap(UiSpace.xs),
                      UiButton(
                        'Install Now',
                        variant: UiButtonVariant.secondary,
                        size: UiSize.sm,
                        onPressed: () {
                          HapticFeedback.lightImpact();
                          service.retryInstallPending();
                        },
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
          if (service.errorMessage != null) ...[
            const UiGap(UiSpace.sm),
            Text(
              service.errorMessage!,
              style: context.text.bodySmall?.copyWith(color: colors.danger),
            ),
          ],
          const UiGap(UiSpace.md),
          if (service.downloading)
            SizedBox(
              width: double.infinity,
              child: UiButton(
                'Cancel download',
                variant: UiButtonVariant.secondary,
                onPressed: service.cancelDownload,
              ),
            )
          else ...[
            SizedBox(
              width: double.infinity,
              child: UiButton(
                service.awaitingPermission ? 'Retry Install' : 'Update Now',
                icon: Icons.download_rounded,
                variant: UiButtonVariant.primary,
                onPressed: () {
                  HapticFeedback.mediumImpact();
                  if (service.awaitingPermission) {
                    service.retryInstallPending();
                  } else {
                    service.downloadAndInstall(release);
                  }
                },
              ),
            ),
            const UiGap(UiSpace.sm),
            Row(
              children: [
                Expanded(
                  child: UiButton(
                    'Later',
                    variant: UiButtonVariant.secondary,
                    onPressed: () => Navigator.of(context).pop(),
                  ),
                ),
                const UiGap(UiSpace.sm),
                Expanded(
                  child: UiButton(
                    'Skip ${release.display}',
                    variant: UiButtonVariant.ghost,
                    onPressed: () async {
                      await service.skipUpdate(release);
                      if (context.mounted) Navigator.of(context).pop();
                    },
                  ),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}
