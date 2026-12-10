// src/utils/naiveTheme.ts — 主界面与悬浮详情窗共用的 naive-ui 语义色主题覆盖
//
// 只映射语义色（主色/信息/错误/边框/文字），不碰 cardColor/modalColor/popoverColor
// 等表面色（原因见 App.vue 注释）。色值用字面量以便 naive-ui 派生 hover/pressed。
import type { GlobalThemeOverrides } from 'naive-ui';

export function buildNaiveThemeOverrides(isDark: boolean): GlobalThemeOverrides {
  const c = isDark
    ? {
        border0: '#1e293b',
        textPrimary: '#e6edf3',
        textTertiary: '#6e7681',
        primary: '#58a6ff',
        primaryHover: '#79b8ff',
        primaryPressed: '#388bfd',
        error: '#f85149',
        errorHover: '#ff7b72',
        errorPressed: '#d13a33',
        accentDim: 'rgba(88, 166, 255, 0.12)',
      }
    : {
        border0: '#d0d7de',
        textPrimary: '#1f2328',
        textTertiary: '#8b949e',
        primary: '#0969da',
        primaryHover: '#2180e0',
        primaryPressed: '#085bb8',
        error: '#d1242f',
        errorHover: '#e5484d',
        errorPressed: '#a40e26',
        accentDim: 'rgba(9, 105, 218, 0.08)',
      };

  return {
    common: {
      primaryColor: c.primary,
      primaryColorHover: c.primaryHover,
      primaryColorPressed: c.primaryPressed,
      primaryColorSuppl: c.primary,
      infoColor: c.primary,
      infoColorHover: c.primaryHover,
      infoColorPressed: c.primaryPressed,
      infoColorSuppl: c.primary,
      errorColor: c.error,
      errorColorHover: c.errorHover,
      errorColorPressed: c.errorPressed,
      errorColorSuppl: c.error,
      borderColor: c.border0,
      dividerColor: c.border0,
      textColorBase: c.textPrimary,
      textColor1: c.textPrimary,
      textColor2: c.textPrimary,
      textColor3: c.textTertiary,
      hoverColor: c.accentDim,
    },
  };
}
