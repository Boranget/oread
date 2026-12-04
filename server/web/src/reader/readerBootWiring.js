import { createBootController } from './readerBoot.js';
import { THEMES, applyTheme } from '../lib/theme.js';
import { READ_MODES } from './readerCommands.js';

// 启动装载与页面生命周期的装配：偏好、目录+正文首屏、心跳、事件注册。
// 读取顺序与原来字面相依的部分（先容器后正文、详情失败不阻塞）由 readerBoot 持有。
export function createBootWiring(d, c) {
  return createBootController({
    api: d.api,
    describeFailure: d.describeFailure,
    resolveStartChapter: d.resolveStartChapter,
    tick: d.tick,
    syncLayoutSettings: d.syncLayoutSettings,
    themes: THEMES,
    modes: READ_MODES,
    getBook: () => d.getBook(),
    getSeed: () => d.getSeed(),
    setInfo: (v) => d.setInfo(v),
    setChapters: (v) => d.setChapters(v),
    setTocLoading: (v) => d.setTocLoading(v),
    setTocError: (v) => d.setTocError(v),
    setContentError: (v) => d.setContentError(v),
    getFont: () => d.getFont(),
    setFont: (v) => d.setFont(v),
    getLineHeight: () => d.getLineHeight(),
    setLineHeight: (v) => d.setLineHeight(v),
    getTheme: () => d.getTheme(),
    setTheme: (v) => d.setTheme(applyTheme(v)),
    getReadMode: () => d.getReadMode(),
    getWidth: () => d.getWidth(),
    setWidth: (v) => d.setWidth(v),
    getFontFamily: () => d.getFontFamily(),
    setFontFamily: (v) => d.setFontFamily(v),
    getRestored: () => d.getRestored(),
    reflowKeepingPlace: (mutate) => c.viewport.reflowKeepingPlace(mutate),
    changeMode: c.commands.changeMode,
    progress: c.progress,
    stats: c.stats,
    gestures: c.gestures,
    openChapter: (pos, opts) => c.chapters.openChapter(pos, opts),
    getWinW: () => window.innerWidth,
    setWinW: (v) => d.setWinW(v),
    chromeAuto: c.chromeAuto,
    noteChromeActivity: c.commands.noteChromeActivity,
    onResize: () => c.layout.onResize(),
  });
}
