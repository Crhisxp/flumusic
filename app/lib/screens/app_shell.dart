// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../src/rust/third_party/flumusic_core/domain/types.dart';
import '../theme/flumusic_theme.dart';
import '../theme/flumusic_tokens.dart';
import '../widgets/ambient_background.dart';
import '../widgets/glass_surface.dart';
import '../widgets/mini_player.dart';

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

  Widget _buildTabContent(
    BuildContext context,
    TabContentBuilder? builder,
    EdgeInsets contentPadding, {
    required String title,
    required String subtitle,
  }) {
    if (builder != null) {
      return builder(context, contentPadding);
    }

    return Padding(
      padding: contentPadding,
      child: Align(
        alignment: Alignment.topLeft,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              title,
              style: FlumusicTypography.headlineLg.copyWith(
                color: FlumusicColors.onSurface,
              ),
            ),
            const SizedBox(height: FlumusicSpacing.sm),
            Text(
              subtitle,
              style: FlumusicTypography.bodyMd.copyWith(
                color: FlumusicColors.onSurfaceVariant,
              ),
            ),
          ],
        ),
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
                _buildTabContent(
                  context,
                  widget.homeBuilder,
                  contentPadding,
                  title: 'Home',
                  subtitle: 'Your recent listening and highlights live here.',
                ),
                _buildTabContent(
                  context,
                  widget.searchBuilder,
                  contentPadding,
                  title: 'Search',
                  subtitle: 'Find tracks, artists, and albums.',
                ),
                _buildTabContent(
                  context,
                  widget.libraryBuilder,
                  contentPadding,
                  title: 'Library',
                  subtitle: 'Saved playlists and local music live here.',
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
                  onTap: widget.onMiniPlayerTap,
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
