// 排版 / 偏好 / 窗口重排的编排层。
// 职责只有三件：改哪个状态、落本地偏好、节流同步服务端；真正的重排交给注入的
// reflowKeepingPlace，DOM 与响应式语句继续留在 Reader.svelte。
export function createLayoutController({
  clamp,
  reflowKeepingPlace,
  saveSettings,
  widthPxFromId,
  fontServerValue,
  writeLocalLayout,
  widthOptions,
  fontStacks,
  applyTheme,
  persistTheme,
  savePref,
  cancelTurns,
  scheduleAuto,
  getFont,
  setFont,
  getLineHeight,
  setLineHeight,
  getWidth,
  setWidth,
  getFontFamily,
  setFontFamily,
  setTheme,
  setSpreadMode,
  setTurnAnimation,
  setZhMode,
  setBrightness,
  setAutoSpeed,
  getReadMode,
  getIsPaged,
  getAutoOn,
  getScrollEl,
  setWinW,
  getWindowWidth = () => (typeof window === 'undefined' ? 0 : window.innerWidth),
  saveDelay = 800,
  resizeDelay = 280,
}) {
  let settingsTimer = null;
  let resizeTimer = null;

  async function applyStyle(mutator) {
    await reflowKeepingPlace(mutator);
    queueSettingsSave();
  }

  function stepFont(delta) {
    applyStyle(() => setFont(clamp(getFont() + delta, 12, 30)));
  }

  function stepLine(delta) {
    applyStyle(() => setLineHeight(clamp(Math.round((getLineHeight() + delta) * 10) / 10, 1.2, 2.6)));
  }

  // 与设置页共用全局主题（html[data-theme]）；写入口只有 theme.setTheme。
  function setThemePreference(t) {
    setTheme(applyTheme(t));
    void persistTheme(t);
  }

  function setPageWidth(w) {
    if (!widthOptions.some((x) => x.id === w)) return;
    writeLocalLayout(w, getFontFamily());
    applyStyle(() => setWidth(w));
  }

  function setFontStack(f) {
    if (!fontStacks[f]) return;
    writeLocalLayout(getWidth(), f);
    applyStyle(() => setFontFamily(f));
  }

  function setSpread(m) {
    if (!['auto', 'on', 'off'].includes(m)) return;
    cancelTurns();
    applyStyle(() => setSpreadMode(m));
    savePref('spread', m);
  }

  function setTurnAnimated(on) {
    const value = on ? 'on' : 'off';
    cancelTurns();
    setTurnAnimation(value);
    savePref('turnAnimation', value);
  }

  function setZh(m) {
    setZhMode(m);
    savePref('zhMode', m);
  }

  function setBrightnessLevel(v) {
    const level = clamp(Number(v), 0, 100);
    setBrightness(level);
    savePref('brightness', level);
  }

  function setAutoSpeedLevel(v) {
    const speed = clamp(Number(v), 1, 10);
    setAutoSpeed(speed);
    savePref('autoSpeed', speed);
    if (getAutoOn() && getIsPaged()) scheduleAuto();
  }

  function queueSettingsSave() {
    clearTimeout(settingsTimer);
    settingsTimer = setTimeout(() => {
      saveSettings({
        font_size: getFont(),
        line_height: getLineHeight(),
        read_mode: getReadMode(),
        page_width: widthPxFromId(getWidth()),
        font_family: fontServerValue(getFontFamily()),
      }).catch(() => {});
    }, saveDelay);
  }

  // 窗口缩放/横竖屏切换：按当前视口顶部段落重排，而不是按章内比例。
  function onResize() {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(async () => {
      if (!getScrollEl()) return;
      await reflowKeepingPlace(() => {
        setWinW(getWindowWidth());
      });
    }, resizeDelay);
  }

  function dispose() {
    clearTimeout(settingsTimer);
    clearTimeout(resizeTimer);
  }

  return {
    applyStyle,
    stepFont,
    stepLine,
    setTheme: setThemePreference,
    setWidth: setPageWidth,
    setFontFamily: setFontStack,
    setSpread,
    setTurnAnimated,
    setZh,
    setBrightness: setBrightnessLevel,
    setAutoSpeed: setAutoSpeedLevel,
    queueSettingsSave,
    onResize,
    dispose,
  };
}
