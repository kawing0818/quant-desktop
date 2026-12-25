// src/utils/naiveTheme.ts — 主界面与悬浮详情窗共用的 naive-ui 语义色主题覆盖
//
// 只映射语义色（主色/信息/错误/边框/文字），不碰 cardColor/modalColor/popoverColor
// 等表面色（原因见 App.vue 注释）。色值用字面量以便 naive-ui 派生 hover/pressed。
import type { GlobalThemeOverrides } from 'naive-ui';

export function buildNaiveThemeOverrides(isDark: boolean): GlobalThemeOverrides {
  const c = isDark
    ? {
        border0: 'rgba(255, 255, 255, 0.08)',
        textPrimary: '#eef2f7',
        textTertiary: '#637085',
        primary: '#4c8dff',
        primaryHover: '#6ba2ff',
        primaryPressed: '#3474e6',
        error: '#f04e58',
        errorHover: '#f56c75',
        errorPressed: '#d63741',
        accentDim: 'rgba(76, 141, 255, 0.14)',
      }
    : {
        border0: 'rgba(15, 23, 42, 0.09)',
        textPrimary: '#0f172a',
        textTertiary: '#8794a8',
        primary: '#2563eb',
        primaryHover: '#3b82f6',
        primaryPressed: '#1d4ed8',
        error: '#d92b3a',
        errorHover: '#e54855',
        errorPressed: '#b91c2b',
        accentDim: 'rgba(37, 99, 235, 0.09)',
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
