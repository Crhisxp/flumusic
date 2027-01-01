import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import 'screens/app_shell.dart';
import 'src/rust/frb_generated.dart';
import 'state/flumusic_controller.dart';
import 'state/flumusic_gateway.dart';
import 'state/platform_media_bridge.dart';
import 'state/visual_preferences_service.dart';
import 'theme/flumusic_theme.dart';
import 'widgets/glass_surface.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  unawaited(LiquidGlassShaderSupport.warmUp());
  await RustLib.init();
  runApp(const FlumusicApp());
}

class FlumusicApp extends StatefulWidget {
  const FlumusicApp({super.key, this.controller});

  final FlumusicController? controller;

  @override
  State<FlumusicApp> createState() => _FlumusicAppState();
}

class _FlumusicAppState extends State<FlumusicApp>
    with WidgetsBindingObserver {
  late FlumusicController _controller;
  late bool _ownsController;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    final FlumusicController? injected = widget.controller;
    if (injected != null) {
      _controller = injected;
      _ownsController = false;
    } else {
      _controller = FlumusicController(
        gateway: const RustFlumusicGateway(),
        bridge: MethodChannelPlatformMediaBridge(),
      );
      _ownsController = true;
      unawaited(_controller.initialize());
    }
  }

  @override
  void didUpdateWidget(covariant FlumusicApp oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      if (_ownsController) {
        _controller.dispose();
      }
      final FlumusicController? injected = widget.controller;
      if (injected != null) {
        _controller = injected;
        _ownsController = false;
      } else {
        _controller = FlumusicController(
          gateway: const RustFlumusicGateway(),
          bridge: MethodChannelPlatformMediaBridge(),
        );
        _ownsController = true;
        unawaited(_controller.initialize());
      }
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(_controller.onAppResumed());
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    if (_ownsController) {
      _controller.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[
        _controller.visualPreferencesService,
        _controller.playbackListenable,
      ]),
      builder: (BuildContext context, _) {
        final VisualPreferencesService prefs =
            _controller.visualPreferencesService;
        final Color accent = prefs.dynamicAccentFromArtwork
            ? _controller.currentPalette.primary
            : prefs.accentColor;
        final ThemeMode resolvedThemeMode = switch (prefs.themeMode) {
          AppThemeMode.system => ThemeMode.system,
          AppThemeMode.light => ThemeMode.light,
          AppThemeMode.dark || AppThemeMode.amoled => ThemeMode.dark,
        };
        return MaterialApp(
          title: 'Flumusic',
          debugShowCheckedModeBanner: false,
          theme: FlumusicTheme.light(accent: accent),
          darkTheme: prefs.themeMode == AppThemeMode.amoled
              ? FlumusicTheme.amoled(accent: accent)
              : FlumusicTheme.dark(accent: accent),
          themeMode: resolvedThemeMode,
          home: AppShell(controller: _controller),
        );
      },
    );
  }
}
