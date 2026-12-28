import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import 'screens/app_shell.dart';
import 'src/rust/frb_generated.dart';
import 'state/flumusic_controller.dart';
import 'state/flumusic_gateway.dart';
import 'state/platform_media_bridge.dart';
import 'theme/flumusic_theme.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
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
    return MaterialApp(
      title: 'Flumusic',
      debugShowCheckedModeBanner: false,
      theme: FlumusicTheme.dark(),
      darkTheme: FlumusicTheme.dark(),
      themeMode: ThemeMode.dark,
      home: AppShell(controller: _controller),
    );
  }
}
