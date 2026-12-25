// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/ambient_background.dart';
import '../widgets/glass_surface.dart';
import '../widgets/mini_player.dart';
import 'home_screen.dart';
import 'library_screen.dart';
import 'now_playing_screen.dart';
import 'search_screen.dart';

enum AppTab { home, search, library }

typedef TabContentBuilder = Widget Function(
  BuildContext context,
  EdgeInsets contentPadding,
);

class AppShell extends StatefulWidget {
  const AppShell({
    super.key,
    this.initialTab = AppTab.home,
    this.playbackState,
    this.onPlayPause,
    this.onMiniPlayerTap,
    this.isPowerSaveMode = false,
    this.ambientColor,
    this.homeBuilder,
    this.searchBuilder,
    this.libraryBuilder,
  });

  final AppTab initialTab;
  final PlaybackState? playbackState;
  final VoidCallback? onPlayPause;
  final VoidCallback? onMiniPlayerTap;
  final bool isPowerSaveMode;
  final Color? ambientColor;
  final TabContentBuilder? homeBuilder;
  final TabContentBuilder? searchBuilder;
  final TabContentBuilder? libraryBuilder;

  @override
  State<AppShell> createState() => _AppShellState();
}

class _AppShellState extends State<AppShell> {
  late AppTab _currentTab;

  @override
  void initState() {
    super.initState();
    _currentTab = widget.initialTab;
  }

  void _handleOpenNowPlaying(BuildContext context, PlaybackState playbackState) {
    if (widget.onMiniPlayerTap != null) {
      widget.onMiniPlayerTap!();
      return;
    }
    final bool disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    Navigator.of(context).push(
      PageRouteBuilder<void>(
        transitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceEnter,
        reverseTransitionDuration:
            disableAnimations ? Duration.zero : FlumusicMotion.surfaceExit,
        pageBuilder: (context, animation, secondaryAnimation) =>
            NowPlayingScreen(
          playbackState: playbackState,
          ambientColor: widget.ambientColor,
          isPowerSaveMode: widget.isPowerSaveMode,
          onPlayPause: widget.onPlayPause,
        ),
        transitionsBuilder: (context, animation, secondaryAnimation, child) {
          if (disableAnimations) {
            return child;
          }
          final curved = CurvedAnimation(
            parent: animation,
            curve: FlumusicMotion.surfaceEnterCurve,
            reverseCurve: FlumusicMotion.surfaceExitCurve,
          );
          return FadeTransition(
            opacity: curved,
            child: SlideTransition(
              position: Tween<Offset>(
                begin: const Offset(0.0, 0.08),
                end: Offset.zero,
              ).animate(curved),
              child: child,
            ),
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final mediaPadding = MediaQuery.paddingOf(context);
    final topSafeInset = mediaPadding.top;
    final bottomSafeInset = mediaPadding.bottom;
    final playbackState = widget.playbackState;
    final hasMiniPlayer = playbackState?.currentTrack != null;

    final reservedBottomPadding = (hasMiniPlayer
            ? FlumusicLayout.bottomOverlayInsetWithMiniPlayer
            : FlumusicLayout.bottomOverlayInsetWithoutMiniPlayer) +
        bottomSafeInset;

    final contentPadding = EdgeInsets.fromLTRB(
      FlumusicSpacing.pageMargin,
      topSafeInset + FlumusicSpacing.md,
      FlumusicSpacing.pageMargin,
      reservedBottomPadding,
    );

    return Scaffold(
      backgroundColor: FlumusicColors.obsidian,
      body: AmbientBackground(
        accentColor: widget.ambientColor,
        isPowerSaveMode: widget.isPowerSaveMode,
        child: Stack(
          fit: StackFit.expand,
          children: [
            IndexedStack(
              index: _currentTab.index,
              children: [
                widget.homeBuilder?.call(context, contentPadding) ??
                    HomeScreen(
                      contentPadding: contentPadding,
                      isPowerSaveMode: widget.isPowerSaveMode,
                      onOpenSearch: () {
                        setState(() {
                          _currentTab = AppTab.search;
                        });
                      },
                    ),
                widget.searchBuilder?.call(context, contentPadding) ??
                    SearchScreen(
                      contentPadding: contentPadding,
                      isPowerSaveMode: widget.isPowerSaveMode,
                    ),
                widget.libraryBuilder?.call(context, contentPadding) ??
                    LibraryScreen(
                      contentPadding: contentPadding,
                      isPowerSaveMode: widget.isPowerSaveMode,
                    ),
              ],
            ),
            if (hasMiniPlayer && playbackState != null)
              Positioned(
                left: FlumusicSpacing.md,
                right: FlumusicSpacing.md,
                bottom: bottomSafeInset +
                    FlumusicLayout.bottomNavHeight +
                    FlumusicLayout.miniPlayerBottomGap,
                child: MiniPlayer(
                  playbackState: playbackState,
                  onPlayPause: widget.onPlayPause ?? () {},
                  onTap: () => _handleOpenNowPlaying(context, playbackState),
                  isPowerSaveMode: widget.isPowerSaveMode,
                ),
              ),
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: _BottomNavBar(
                currentTab: _currentTab,
                bottomSafeInset: bottomSafeInset,
                isPowerSaveMode: widget.isPowerSaveMode,
                onTabSelected: (tab) {
                  if (_currentTab == tab) {
                    return;
                  }
                  setState(() {
                    _currentTab = tab;
                  });
                },
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _BottomNavBar extends StatelessWidget {
  const _BottomNavBar({
    required this.currentTab,
    required this.bottomSafeInset,
    required this.isPowerSaveMode,
    required this.onTabSelected,
  });

  final AppTab currentTab;
  final double bottomSafeInset;
  final bool isPowerSaveMode;
  final ValueChanged<AppTab> onTabSelected;

  @override
  Widget build(BuildContext context) {
    return GlassSurface(
      borderRadius: 0,
      isPowerSaveMode: isPowerSaveMode,
      backgroundColor: FlumusicColors.surface.withValues(alpha: 0.72),
      borderColor: FlumusicColors.glassBorder,
      padding: EdgeInsets.only(bottom: bottomSafeInset),
      child: SizedBox(
        height: FlumusicLayout.bottomNavHeight,
        child: Row(
          children: [
            _NavItem(
              icon: Icons.home_rounded,
              label: 'Home',
              selected: currentTab == AppTab.home,
              onTap: () => onTabSelected(AppTab.home),
            ),
            _NavItem(
              icon: Icons.search_rounded,
              label: 'Search',
              selected: currentTab == AppTab.search,
              onTap: () => onTabSelected(AppTab.search),
            ),
            _NavItem(
              icon: Icons.library_music_rounded,
              label: 'Library',
              selected: currentTab == AppTab.library,
              onTap: () => onTabSelected(AppTab.library),
            ),
          ],
        ),
      ),
    );
  }
}

class _NavItem extends StatelessWidget {
  const _NavItem({
    required this.icon,
    required this.label,
    required this.selected,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final color = selected
        ? FlumusicColors.accent
        : FlumusicColors.onSurfaceVariant;

    return Expanded(
      child: Semantics(
        selected: selected,
        button: true,
        label: label,
        child: Material(
          type: MaterialType.transparency,
          child: InkWell(
            onTap: onTap,
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Icon(icon, color: color, size: 24),
                const SizedBox(height: FlumusicSpacing.xs),
                Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: FlumusicTypography.labelSm.copyWith(color: color),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
