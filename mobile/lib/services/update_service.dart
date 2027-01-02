import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;
import 'package:shared_preferences/shared_preferences.dart';

import 'relay_controller.dart';

const _kAutoCheckKey = 'cortex_auto_update_v1';
const _kSkippedBuildKey = 'cortex_skipped_update_build_v1';
const _kDefaultManifestPath = '/downloads/mobile-version.json';

class AppVersion {
  const AppVersion({required this.version, required this.buildNumber});

  final String version;
  final int buildNumber;

  String get display => 'v$version';
}

class UpdateRelease {
  const UpdateRelease({
    required this.version,
    required this.buildNumber,
    required this.apkUrl,
    this.releaseUrl,
    this.notes = '',
    this.publishedAt,
  });

  final String version;
  final int buildNumber;
  final String apkUrl;
  final String? releaseUrl;
  final String notes;
  final String? publishedAt;

  String get display => 'v$version';

  static UpdateRelease? fromJson(Map<String, dynamic> j) {
    final version = (j['version'] ?? '').toString().trim();
    final apkUrl = (j['apkUrl'] ?? '').toString().trim();
    final buildNumber = (j['buildNumber'] as num?)?.toInt() ?? 0;
    if (version.isEmpty || !isSafeUpdateUrl(apkUrl)) return null;
    final releaseUrl = j['releaseUrl']?.toString().trim();
    return UpdateRelease(
      version: version,
      buildNumber: buildNumber,
      apkUrl: apkUrl,
      releaseUrl: releaseUrl != null && isSafeUpdateUrl(releaseUrl) ? releaseUrl : null,
      notes: (j['notes'] ?? '').toString().trim(),
      publishedAt: j['publishedAt']?.toString().trim(),
    );
  }
}

/// Only allow HTTPS URLs (or local loopback for development) for update manifests and APKs.
bool isSafeUpdateUrl(String raw) {
  final uri = Uri.tryParse(raw.trim());
  if (uri == null || !uri.hasScheme || uri.host.isEmpty) return false;
  if (uri.scheme == 'https') return true;
  if (uri.scheme == 'http' && (uri.host == 'localhost' || uri.host == '127.0.0.1' || uri.host == '10.0.2.2')) {
    return true;
  }
  return false;
}

/// Compares dotted semantic version strings (e.g. "1.5.0" vs "1.4.2").
int compareSemver(String a, String b) {
  List<int> parse(String s) {
    final clean = s.trim().replaceFirst(RegExp(r'^v'), '').split('+').first.split('-').first;
    return clean.split('.').map((p) => int.tryParse(p) ?? 0).toList();
  }

  final pa = parse(a);
  final pb = parse(b);
  final len = pa.length > pb.length ? pa.length : pb.length;
  for (var i = 0; i < len; i++) {
    final va = i < pa.length ? pa[i] : 0;
    final vb = i < pb.length ? pb[i] : 0;
    if (va != vb) return va.compareTo(vb);
  }
  return 0;
}

/// Returns true if [remote] is newer than [current].
bool isUpdateAvailable(AppVersion current, UpdateRelease remote) {
  if (remote.buildNumber > 0 && current.buildNumber > 0) {
    if (remote.buildNumber != current.buildNumber) {
      return remote.buildNumber > current.buildNumber;
    }
  }
  return compareSemver(remote.version, current.version) > 0;
}

class UpdateService extends ChangeNotifier {
  UpdateService._();
  static final UpdateService instance = UpdateService._();

  static const _channel = MethodChannel('in.itsash.cortex_mobile/updater');

  AppVersion currentVersion = const AppVersion(version: '1.5.0', buildNumber: 6);
  UpdateRelease? availableUpdate;
  bool autoCheck = true;
  int? skippedBuild;

  bool checking = false;
  bool downloading = false;
  double? downloadProgress;
  int downloadedBytes = 0;
  int totalBytes = 0;
  bool awaitingPermission = false;
  String? errorMessage;

  String? _pendingApkPath;
  DateTime? _lastAutoCheck;
  int? _autoPromptedBuild;
  http.Client? _downloadClient;

  bool get shouldAutoPrompt {
    final upd = availableUpdate;
    if (upd == null || !autoCheck) return false;
    if (skippedBuild != null && upd.buildNumber <= skippedBuild!) return false;
    if (_autoPromptedBuild == upd.buildNumber) return false;
    return true;
  }

  void markAutoPrompted(UpdateRelease release) {
    _autoPromptedBuild = release.buildNumber;
  }

  Future<void> init() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      autoCheck = prefs.getBool(_kAutoCheckKey) ?? true;
      skippedBuild = prefs.getInt(_kSkippedBuildKey);
    } catch (_) {
      // keep defaults
    }
    if (!kIsWeb && Platform.isAndroid) {
      try {
        final raw = await _channel.invokeMapMethod<String, dynamic>('getAppVersion');
        if (raw != null) {
          final v = (raw['version'] ?? '').toString().trim();
          final b = (raw['buildNumber'] as num?)?.toInt() ?? 0;
          if (v.isNotEmpty && b > 0) {
            currentVersion = AppVersion(version: v, buildNumber: b);
          }
        }
      } catch (_) {
        // ignore on unsupported platforms or tests
      }
    }
    notifyListeners();
  }

  Future<void> setAutoCheck(bool enabled) async {
    autoCheck = enabled;
    notifyListeners();
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setBool(_kAutoCheckKey, enabled);
    } catch (_) {}
  }

  Future<void> skipUpdate(UpdateRelease release) async {
    skippedBuild = release.buildNumber;
    _autoPromptedBuild = release.buildNumber;
    notifyListeners();
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setInt(_kSkippedBuildKey, release.buildNumber);
    } catch (_) {}
  }

  Future<UpdateRelease?> checkForUpdate({String? serverUrl, bool manual = false}) async {
    if (checking) return availableUpdate;
    if (!manual) {
      if (!autoCheck) return null;
      final last = _lastAutoCheck;
      if (last != null && DateTime.now().difference(last) < const Duration(minutes: 30)) {
        return availableUpdate;
      }
      _lastAutoCheck = DateTime.now();
    }

    checking = true;
    errorMessage = null;
    notifyListeners();

    final candidates = <String>[];
    final primary = (serverUrl ?? '').trim().replaceAll(RegExp(r'/+$'), '');
    if (primary.isNotEmpty && isSafeUpdateUrl(primary)) {
      candidates.add('$primary$_kDefaultManifestPath');
    }
    final fallback = '${kDefaultRelayUrl.replaceAll(RegExp(r'/+$'), '')}$_kDefaultManifestPath';
    if (!candidates.contains(fallback)) {
      candidates.add(fallback);
    }

    try {
      UpdateRelease? remote;
      String? lastErr;
      for (final url in candidates) {
        try {
          final res = await http
              .get(Uri.parse(url), headers: {'Accept': 'application/json', 'Cache-Control': 'no-cache'})
              .timeout(const Duration(seconds: 8));
          if (res.statusCode == 200) {
            final decoded = jsonDecode(res.body);
            if (decoded is Map<String, dynamic>) {
              remote = UpdateRelease.fromJson(decoded);
              if (remote != null) break;
            }
          } else {
            lastErr = 'HTTP ${res.statusCode}';
          }
        } catch (e) {
          lastErr = e.toString();
        }
      }

      if (remote == null) {
        if (manual) {
          errorMessage = 'Could not check for updates${lastErr != null ? ' ($lastErr)' : ''}.';
        }
        return null;
      }

      if (isUpdateAvailable(currentVersion, remote)) {
        availableUpdate = remote;
        return remote;
      } else {
        availableUpdate = null;
        return null;
      }
    } finally {
      checking = false;
      notifyListeners();
    }
  }

  Future<void> downloadAndInstall(UpdateRelease release) async {
    if (downloading) return;
    if (kIsWeb || !Platform.isAndroid) {
      errorMessage = 'In-app APK installation is supported on Android.';
      notifyListeners();
      return;
    }
    if (!isSafeUpdateUrl(release.apkUrl)) {
      errorMessage = 'Refused insecure update download URL.';
      notifyListeners();
      return;
    }

    downloading = true;
    awaitingPermission = false;
    downloadProgress = null;
    downloadedBytes = 0;
    totalBytes = 0;
    errorMessage = null;
    notifyListeners();

    File? targetFile;
    IOSink? sink;
    final client = http.Client();
    _downloadClient = client;

    try {
      final dirPath = await _channel.invokeMethod<String>('getUpdateDir');
      if (dirPath == null || dirPath.isEmpty) {
        throw Exception('Could not access app update cache directory.');
      }
      final dir = Directory(dirPath);
      if (dir.existsSync()) {
        for (final entry in dir.listSync()) {
          if (entry is File && entry.path.endsWith('.apk')) {
            try {
              entry.deleteSync();
            } catch (_) {}
          }
        }
      }

      final filePath = '$dirPath/cortex-mobile-${release.buildNumber}.apk';
      targetFile = File(filePath);

      final req = http.Request('GET', Uri.parse(release.apkUrl));
      final streamed = await client.send(req).timeout(const Duration(seconds: 30));
      if (streamed.statusCode != 200) {
        throw Exception('Download failed (HTTP ${streamed.statusCode}).');
      }

      totalBytes = streamed.contentLength ?? 0;
      sink = targetFile.openWrite();

      final headerBytes = <int>[];
      var lastNotify = DateTime.now();

      await for (final chunk in streamed.stream.timeout(const Duration(seconds: 45))) {
        if (headerBytes.length < 4) {
          final need = 4 - headerBytes.length;
          headerBytes.addAll(chunk.take(need));
        }
        sink.add(chunk);
        downloadedBytes += chunk.length;
        if (totalBytes > 0) {
          downloadProgress = (downloadedBytes / totalBytes).clamp(0.0, 1.0);
        }
        final now = DateTime.now();
        if (now.difference(lastNotify) >= const Duration(milliseconds: 120)) {
          lastNotify = now;
          notifyListeners();
        }
      }

      await sink.flush();
      await sink.close();
      sink = null;

      // Verify APK ZIP magic header (PK\x03\x04)
      if (headerBytes.length < 4 ||
          headerBytes[0] != 0x50 ||
          headerBytes[1] != 0x4B ||
          headerBytes[2] != 0x03 ||
          headerBytes[3] != 0x04) {
        throw Exception('Downloaded file is not a valid Android APK.');
      }

      downloadProgress = 1.0;
      _pendingApkPath = filePath;
      downloading = false;
      notifyListeners();

      await _triggerInstall(filePath);
    } catch (e) {
      await sink?.close();
      if (targetFile != null && targetFile.existsSync()) {
        try {
          targetFile.deleteSync();
        } catch (_) {}
      }
      downloading = false;
      downloadProgress = null;
      errorMessage = e.toString().replaceFirst('Exception: ', '');
      notifyListeners();
    } finally {
      client.close();
      if (_downloadClient == client) _downloadClient = null;
    }
  }

  void cancelDownload() {
    _downloadClient?.close();
    _downloadClient = null;
    downloading = false;
    downloadProgress = null;
    notifyListeners();
  }

  Future<void> openPermissionSettings() async {
    if (kIsWeb || !Platform.isAndroid) return;
    try {
      await _channel.invokeMethod<bool>('openInstallPermissionSettings');
    } catch (_) {}
  }

  Future<void> resumePendingInstall() async {
    final path = _pendingApkPath;
    if (!awaitingPermission || path == null || kIsWeb || !Platform.isAndroid) return;
    try {
      final allowed = await _channel.invokeMethod<bool>('canInstallPackages') ?? false;
      if (allowed) {
        awaitingPermission = false;
        notifyListeners();
        await _triggerInstall(path);
      }
    } catch (_) {}
  }

  Future<void> retryInstallPending() async {
    final path = _pendingApkPath;
    if (path == null) return;
    await _triggerInstall(path);
  }

  Future<void> _triggerInstall(String path) async {
    try {
      final status = await _channel.invokeMethod<String>('installApk', {'path': path});
      if (status == 'needs_permission') {
        awaitingPermission = true;
        errorMessage = null;
        notifyListeners();
      } else {
        awaitingPermission = false;
        errorMessage = null;
        notifyListeners();
      }
    } catch (e) {
      errorMessage = 'Could not start installer: $e';
      notifyListeners();
    }
  }
}
