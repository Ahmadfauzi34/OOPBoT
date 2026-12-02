package io.jeph.oopbot.ui.theme

import io.jeph.oopbot.core.model.AppTheme

/** This theme's palette, with [systemDark] saying whether the phone is in dark mode. */
fun AppTheme.colors(systemDark: Boolean): OopbotColors = when (this) {
  AppTheme.System -> if (systemDark) StoneColors else PorcelainColors
  AppTheme.Porcelain -> PorcelainColors
  AppTheme.Clay -> ClayColors
  AppTheme.Cobalt -> CobaltColors
  AppTheme.Stone -> StoneColors
  AppTheme.Obsidian -> ObsidianColors
}
