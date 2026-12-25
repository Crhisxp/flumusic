import 'package:flutter/widgets.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  runApp(const FlumusicPlaceholderApp());
}

class FlumusicPlaceholderApp extends StatelessWidget {
  const FlumusicPlaceholderApp({super.key});

  @override
  Widget build(BuildContext context) {
    return const Directionality(
      textDirection: TextDirection.ltr,
      child: SizedBox.shrink(),
    );
  }
}
