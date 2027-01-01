import 'dart:typed_data';

// ignore: deprecated_member_use
import 'package:flutter/material.dart' hide RepeatMode;
import 'package:flutter_test/flutter_test.dart';

import 'package:flumusic/state/album_palette_service.dart';
import 'package:flumusic/state/visual_preferences_service.dart';
import 'package:flumusic/theme/flumusic_theme.dart';
import 'package:flumusic/theme/flumusic_tokens.dart';
import 'package:flumusic/widgets/ambient_background.dart';
import 'package:flumusic/widgets/mini_player.dart';
import 'package:flumusic/src/rust/third_party/flumusic_core/domain/types.dart';

Uint8List _solidRgba(int r, int g, int b, {int a = 255, int pixels = 576}) {
  final Uint8List data = Uint8List(pixels * 4);
  for (int i = 0; i < pixels; i++) {
    final int offset = i * 4;
    data[offset] = r;
    data[offset + 1] = g;
    data[offset + 2] = b;
    data[offset + 3] = a;
  }
  return data;
}

Uint8List _mixedRgba(List<({int r, int g, int b, int a, int count})> bands) {
  final BytesBuilder builder = BytesBuilder();
  for (final band in bands) {
    for (int i = 0; i < band.count; i++) {
      builder.addByte(band.r);
      builder.addByte(band.g);
      builder.addByte(band.b);
      builder.addByte(band.a);
    }
  }
  return builder.toBytes();
}

Color _blendOver(Color foreground, Color background, double alpha) {
  return Color.alphaBlend(foreground.withValues(alpha: alpha), background);
}

void main() {
  group('AlbumPalette value semantics', () {
    test('supports equality and hashCode', () {
      const AlbumPalette a = AlbumPalette(
        primary: Color(0xFF334488),
        secondary: Color(0xFF223366),
        accentMuted: Color(0xFF1A2244),
      );
      const AlbumPalette b = AlbumPalette(
        primary: Color(0xFF334488),
        secondary: Color(0xFF223366),
        accentMuted: Color(0xFF1A2244),
      );
      expect(a, equals(b));
      expect(a.hashCode, equals(b.hashCode));
      expect(AlbumPalette.fallback, isNot(equals(a)));
    });

    test('fallback passes dark backdrop contrast checks', () {
      final AlbumPalette fallback = AlbumPalette.fallback;
      expect(
        wcagContrastRatio(FlumusicColors.onSurface, fallback.primary),
        greaterThanOrEqualTo(4.5),
      );
      expect(
        wcagContrastRatio(FlumusicColors.onSurface, fallback.secondary),
        greaterThanOrEqualTo(4.5),
      );
      expect(
        wcagContrastRatio(FlumusicColors.onSurface, fallback.accentMuted),
        greaterThanOrEqualTo(4.5),
      );

      final Color blendedWash =
          _blendOver(fallback.primary, FlumusicColors.obsidian, 0.34);
      expect(
        wcagContrastRatio(FlumusicColors.onSurfaceVariant, blendedWash),
        greaterThanOrEqualTo(4.5),
      );
    });
  });

  group('extractPaletteFromRgba & clampForDarkBackdrop', () {
    test('returns fallback for empty, transparent, near-black, or near-white input',
        () {
      expect(extractPaletteFromRgba(Uint8List(0)), AlbumPalette.fallback);
      expect(
        extractPaletteFromRgba(_solidRgba(255, 0, 0, a: 0)),
        AlbumPalette.fallback,
      );
      expect(
        extractPaletteFromRgba(_solidRgba(3, 3, 3)),
        AlbumPalette.fallback,
      );
      expect(
        extractPaletteFromRgba(_solidRgba(252, 252, 252)),
        AlbumPalette.fallback,
      );
    });

    test('quantizes dominant and distinct secondary hue buckets from RGBA', () {
      final Uint8List bytes = _mixedRgba(<({int r, int g, int b, int a, int count})>[
        (r: 20, g: 120, b: 255, a: 255, count: 380), // dominant blue
        (r: 255, g: 90, b: 40, a: 255, count: 160), // secondary orange
        (r: 0, g: 0, b: 0, a: 255, count: 20), // ignored black
        (r: 255, g: 255, b: 255, a: 0, count: 16), // ignored transparent
      ]);

      final AlbumPalette palette = extractPaletteFromRgba(bytes);
      final HSLColor primaryHsl = HSLColor.fromColor(palette.primary);
      final HSLColor secondaryHsl = HSLColor.fromColor(palette.secondary);

      // Blue sits roughly around 210°; orange around 15°.
      expect(primaryHsl.hue, inInclusiveRange(190.0, 240.0));
      expect(
        secondaryHsl.hue < 45.0 || secondaryHsl.hue > 330.0,
        isTrue,
      );
    });

    test('clamps extreme bright neon colors for safe WCAG dark-mode contrast',
        () {
      final List<Color> neonSeeds = <Color>[
        const Color(0xFFFFFF00), // pure yellow
        const Color(0xFF00FF66), // neon green
        const Color(0xFF00FFFF), // cyan
        const Color(0xFFFF00FF), // magenta
        const Color(0xFFFFFFFF), // white
        const Color(0xFF000000), // black
      ];

      for (final Color seed in neonSeeds) {
        final Color clamped = clampForDarkBackdrop(seed);
        final HSLColor hsl = HSLColor.fromColor(clamped);

        expect(hsl.lightness, inInclusiveRange(0.24 - 0.01, 0.44 + 0.01));
        expect(hsl.saturation, inInclusiveRange(0.26 - 0.01, 0.72 + 0.01));
        expect(
          wcagContrastRatio(FlumusicColors.onSurface, clamped),
          greaterThanOrEqualTo(4.5),
          reason: 'White text must remain readable on $clamped (from $seed)',
        );

        final Color ambientBlended =
            _blendOver(clamped, FlumusicColors.obsidian, 0.34);
        expect(
          wcagContrastRatio(FlumusicColors.onSurfaceVariant, ambientBlended),
          greaterThanOrEqualTo(4.5),
          reason: 'Muted text must remain readable over ambient wash of $seed',
        );
      }
    });
  });

  group('AlbumPaletteService LRU cache', () {
    test('evicts least-recently-used entry past 50 entries and promotes on hit',
        () async {
      int loaderCalls = 0;
      final AlbumPaletteService service = AlbumPaletteService(
        maxEntries: 50,
        pixelLoader: (String url) async {
          loaderCalls++;
          final int index = int.parse(url.split('/').last);
          return _solidRgba(
            (index * 47) % 256,
            (index * 83) % 256,
            (index * 131) % 256,
          );
        },
      );

      // Fill cache to capacity (0..49).
      for (int i = 0; i < 50; i++) {
        await service.extractForUrl('https://art.test/$i');
      }
      expect(service.cacheLength, 50);
      expect(loaderCalls, 50);

      // Promote entry 0 via synchronous getCached hit.
      expect(service.getCached('https://art.test/0'), isNotNull);

      // Fetching entry 50 should evict entry 1 (now oldest), NOT entry 0.
      await service.extractForUrl('https://art.test/50');
      expect(service.cacheLength, 50);
      expect(service.getCached('https://art.test/0'), isNotNull);
      expect(service.getCached('https://art.test/1'), isNull);
      expect(service.getCached('https://art.test/50'), isNotNull);

      // Cached lookup must not invoke loader again.
      await service.extractForUrl('https://art.test/0');
      expect(loaderCalls, 51);
    });

    test('returns fallback without caching when loader throws or returns null',
        () async {
      int attempts = 0;
      final AlbumPaletteService service = AlbumPaletteService(
        pixelLoader: (String url) async {
          attempts++;
          if (attempts == 1) {
            throw Exception('network error');
          }
          if (attempts == 2) {
            return null;
          }
          return _solidRgba(40, 120, 220);
        },
      );

      expect(
        await service.extractForUrl('https://art.test/flaky'),
        AlbumPalette.fallback,
      );
      expect(service.cacheLength, 0);

      expect(
        await service.extractForUrl('https://art.test/flaky'),
        AlbumPalette.fallback,
      );
      expect(service.cacheLength, 0);

      final AlbumPalette recovered =
          await service.extractForUrl('https://art.test/flaky');
      expect(recovered, isNot(AlbumPalette.fallback));
      expect(service.cacheLength, 1);
    });
  });

  group('Palette widget integration', () {
    testWidgets(
      'AmbientBackground uses 550ms AnimatedContainer in normal mode and static boxes in power-save mode',
      (WidgetTester tester) async {
        const AlbumPalette palette = AlbumPalette(
          primary: Color(0xFF1F5DA3),
          secondary: Color(0xFF2E3B78),
          accentMuted: Color(0xFF1C2D4F),
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: const Scaffold(
              body: AmbientBackground(
                palette: palette,
                child: Text('Dynamic'),
              ),
            ),
          ),
        );

        final AnimatedContainer container = tester.widget<AnimatedContainer>(
          find.byType(AnimatedContainer).first,
        );
        expect(container.duration, const Duration(milliseconds: 550));
        expect(container.curve, Curves.easeOutCubic);
        expect(find.byType(BackdropFilter), findsNothing);

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: const Scaffold(
              body: AmbientBackground(
                palette: palette,
                isPowerSaveMode: true,
                child: Text('Static'),
              ),
            ),
          ),
        );

        expect(find.byType(AnimatedContainer), findsNothing);
      },
    );

    testWidgets(
      'MiniPlayer applies subtle palette gradient, tinted progress bar, and selective native BackdropFilter',
      (WidgetTester tester) async {
        const AlbumPalette palette = AlbumPalette(
          primary: Color(0xFF1F5DA3),
          secondary: Color(0xFF2E3B78),
          accentMuted: Color(0xFF1C2D4F),
        );
        final Track track = Track(
          id: const TrackId(provider: ProviderId.localFile, externalId: 'p1'),
          title: 'Azure Lights',
          artist: 'Horizon',
          durationMs: BigInt.from(180000),
          explicit: false,
        );
        final PlaybackState state = PlaybackState(
          status: PlaybackStatus.playing,
          currentTrack: track,
          positionMs: BigInt.from(60000),
          bufferedMs: BigInt.from(120000),
          durationMs: BigInt.from(180000),
          queueIndex: BigInt.zero,
          repeatMode: RepeatMode.off,
          shuffleEnabled: false,
          audioFocusDucked: false,
          outputLatencyMs: 0,
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: FlumusicTheme.dark(),
            home: FlumusicVisualStyleScope(
              style: FlumusicVisualStyle.liquidGlass,
              child: Scaffold(
                body: MiniPlayer(
                  playbackState: state,
                  ambientPalette: palette,
                  onPlayPause: () {},
                ),
              ),
            ),
          ),
        );

        expect(find.byType(BackdropFilter), findsOneWidget);
        final LinearProgressIndicator bar =
            tester.widget<LinearProgressIndicator>(
          find.byType(LinearProgressIndicator),
        );
        final AlwaysStoppedAnimation<Color> anim =
            bar.valueColor! as AlwaysStoppedAnimation<Color>;
        expect(anim.value, isNot(FlumusicColors.accent));
        expect(
          anim.value,
          Color.lerp(palette.primary, Colors.white, 0.35),
        );
      },
    );
  });
}
