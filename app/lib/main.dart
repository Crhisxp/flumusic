// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import 'screens/app_shell.dart';
import 'src/rust/frb_generated.dart';
import 'theme/flumusic_theme.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  runApp(const FlumusicApp());
}

class FlumusicApp extends StatelessWidget {
  const FlumusicApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Flumusic',
      debugShowCheckedModeBanner: false,
      theme: FlumusicTheme.dark(),
      darkTheme: FlumusicTheme.dark(),
      themeMode: ThemeMode.dark,
      home: const AppShell(),
    );
  }
}
