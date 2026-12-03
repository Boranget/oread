import test from 'node:test';
import assert from 'node:assert/strict';
import {
  SINGLE_FACE_POLICY,
  faceIndex,
  faceFor,
  facePage,
  ghostIndexFor,
  ghostPageFor,
  staticSideFor,
  staticFaceFor,
  viewFaces,
  buildTurnScene,
} from './readerFaces.js';

const pages = ['A', 'B', 'C', 'D', 'E', 'F'];

function names(faces) {
  return faces.map((face) => face.page);
}

function ghosts(faces) {
  return faces.map((face) => face.ghost);
}

function panelNames(panels) {
  return panels.map((panel) => panel.face.page);
}

function staticView(list, viewIndex, per) {
  return viewFaces(list, viewIndex, per, { spread: per === 2 });
}

test('单页默认 recto：每一页的背面都是下一页', () => {
  assert.equal(SINGLE_FACE_POLICY, 'recto');
  assert.equal(ghostPageFor(pages, 0), 'B');
  assert.equal(ghostPageFor(pages, 1), 'C');
  assert.equal(ghostPageFor(pages, 5), null);
  assert.equal(faceFor(pages, 0).ghostIndex, 1);
});

test('单页 parity：奇数页背面是下一页，偶数页背面是上一页', () => {
  assert.equal(ghostPageFor(pages, 0, { policy: 'parity' }), null);
  assert.equal(ghostPageFor(pages, 1, { policy: 'parity' }), 'C');
  assert.equal(ghostPageFor(pages, 2, { policy: 'parity' }), 'B');
  assert.equal(ghostPageFor(pages, 3, { policy: 'parity' }), 'E');
  assert.equal(ghostPageFor(pages, 5, { policy: 'parity' }), null);
});

test('跨页按真实书页配对：左页看上一页，右页看下一页', () => {
  assert.equal(ghostPageFor(pages, 0, { spread: true }), null);
  assert.equal(ghostPageFor(pages, 1, { spread: true }), 'C');
  assert.equal(ghostPageFor(pages, 2, { spread: true }), 'B');
  assert.equal(ghostPageFor(pages, 3, { spread: true }), 'E');
  assert.equal(ghostPageFor(pages, 4, { spread: true }), 'D');
  assert.equal(ghostPageFor(pages, 5, { spread: true }), null);
});

test('越界和非法索引不会产生透印', () => {
  assert.equal(facePage(pages, -1), null);
  assert.equal(facePage(pages, 6), null);
  assert.equal(facePage(pages, 1.5), null);
  assert.equal(facePage(null, 0), null);
  assert.equal(ghostIndexFor(pages, 0, { spread: true }), -1);
  assert.equal(ghostIndexFor(pages, 5), -1);
  assert.equal(ghostIndexFor(undefined, 0), -1);
  assert.equal(ghostPageFor(undefined, 0), null);
  assert.equal(faceIndex(undefined, undefined), 0);
});

test('静态页带：跨页 view 的两面与槽位对应', () => {
  const first = staticView(pages, 0, 2);
  assert.deepEqual(names(first), ['A', 'B']);
  assert.deepEqual(ghosts(first), [null, 'C']);

  const second = staticView(pages, 1, 2);
  assert.deepEqual(names(second), ['C', 'D']);
  assert.deepEqual(ghosts(second), ['B', 'E']);

  const last = staticView(pages, 2, 2);
  assert.deepEqual(names(last), ['E', 'F']);
  assert.deepEqual(ghosts(last), ['D', null]);
});

test('静态页带：单页模式默认透印下一页', () => {
  const first = staticView(pages, 0, 1);
  assert.deepEqual(names(first), ['A']);
  assert.deepEqual(ghosts(first), ['B']);

  const last = staticView(pages, 5, 1);
  assert.deepEqual(names(last), ['F']);
  assert.deepEqual(ghosts(last), [null]);
});

test('静态槽位：左右页和单页的侧别', () => {
  assert.equal(staticSideFor(0, 2), 'left');
  assert.equal(staticSideFor(1, 2), 'right');
  assert.equal(staticSideFor(0, 1), 'single');
});

test('扁平 face 与静态槽位完全一致', () => {
  for (let viewIndex = 0; viewIndex < 3; viewIndex += 1) {
    for (let slot = 0; slot < 2; slot += 1) {
      assert.deepEqual(
        faceFor(pages, viewIndex * 2 + slot, { spread: true }),
        staticFaceFor(pages, viewIndex, slot, 2)
      );
    }
  }
  for (let index = 0; index < pages.length; index += 1) {
    assert.deepEqual(
      faceFor(pages, index),
      staticFaceFor(pages, index, 0, 1)
    );
  }
});

test('跨页向前：开始/结束面等于旧/新静态页带', () => {
  const scene = buildTurnScene(
    { spread: true, dir: 1, oldIndex: 0, newIndex: 1, oldPages: pages, newPages: pages },
    { pageW: 300, viewW: 600 }
  );

  assert.equal(scene.per, 2);
  assert.deepEqual(names(scene.startFaces), ['A', 'B']);
  assert.deepEqual(names(scene.landingFaces), ['C', 'D']);
  assert.deepEqual(scene.startFaces, staticView(pages, 0, 2));
  assert.deepEqual(scene.landingFaces, staticView(pages, 1, 2));

  // 不动的左页、露出的新右页、翻动的右页（正面旧右、背面新左）。
  assert.deepEqual(panelNames(scene.panels), ['A', 'D']);
  assert.equal(scene.panels[0].left, 0);
  assert.equal(scene.panels[1].left, 300);
  assert.equal(scene.leaf.left, 300);
  assert.equal(scene.leaf.width, 300);
  assert.equal(scene.leaf.kind, 'out');
  assert.deepEqual(names([scene.leaf.front, scene.leaf.back]), ['B', 'C']);

  // 正面透印下一页，背面透印上一页，分别和旧/新静态面一致。
  assert.equal(scene.leaf.front.ghost, 'C');
  assert.equal(scene.leaf.back.ghost, 'B');
});

test('跨页向后：右页不动，左页翻走', () => {
  const scene = buildTurnScene(
    { spread: true, dir: -1, oldIndex: 1, newIndex: 0, oldPages: pages, newPages: pages },
    { pageW: 300, viewW: 600 }
  );

  assert.deepEqual(names(scene.startFaces), ['C', 'D']);
  assert.deepEqual(names(scene.landingFaces), ['A', 'B']);
  assert.deepEqual(scene.startFaces, staticView(pages, 1, 2));
  assert.deepEqual(scene.landingFaces, staticView(pages, 0, 2));

  assert.deepEqual(panelNames(scene.panels), ['A', 'D']);
  assert.equal(scene.panels[0].left, 0);
  assert.equal(scene.panels[1].left, 300);
  assert.equal(scene.leaf.left, 0);
  assert.equal(scene.leaf.width, 300);
  assert.equal(scene.leaf.kind, 'in');
  assert.deepEqual(names([scene.leaf.front, scene.leaf.back]), ['C', 'B']);
  assert.equal(scene.leaf.front.ghost, 'B');
  assert.equal(scene.leaf.back.ghost, 'C');
});

test('单页向前：旧页翻走，露出新页', () => {
  const scene = buildTurnScene(
    { spread: false, dir: 1, oldIndex: 0, newIndex: 1, oldPages: pages, newPages: pages },
    { pageW: 300, viewW: 300 }
  );

  assert.equal(scene.per, 1);
  assert.deepEqual(names(scene.startFaces), ['A']);
  assert.deepEqual(names(scene.landingFaces), ['B']);
  assert.deepEqual(scene.startFaces, staticView(pages, 0, 1));
  assert.deepEqual(scene.landingFaces, staticView(pages, 1, 1));

  assert.deepEqual(panelNames(scene.panels), ['B']);
  assert.equal(scene.panels[0].width, 300);
  assert.equal(scene.leaf.left, 0);
  assert.equal(scene.leaf.width, 300);
  assert.equal(scene.leaf.kind, 'out');
  assert.deepEqual(names([scene.leaf.front, scene.leaf.back]), ['A', 'B']);
  assert.equal(scene.leaf.front.ghost, 'B');
  assert.equal(scene.leaf.back.ghost, 'C');
});

test('单页向后：从背面开始，正面转回来', () => {
  const scene = buildTurnScene(
    { spread: false, dir: -1, oldIndex: 2, newIndex: 1, oldPages: pages, newPages: pages },
    { pageW: 300, viewW: 300 }
  );

  assert.deepEqual(names(scene.startFaces), ['C']);
  assert.deepEqual(names(scene.landingFaces), ['B']);
  assert.deepEqual(scene.startFaces, staticView(pages, 2, 1));
  assert.deepEqual(scene.landingFaces, staticView(pages, 1, 1));

  assert.deepEqual(panelNames(scene.panels), ['C']);
  assert.equal(scene.leaf.left, 0);
  assert.equal(scene.leaf.kind, 'in-single');
  assert.deepEqual(names([scene.leaf.front, scene.leaf.back]), ['B', 'C']);
  // 背面是旧页 C，按 recto 规则它的透印是下一页 D。
  // 正面新页 B 的透印是 C，和落地后的静态页一致。
  assert.equal(scene.leaf.front.ghost, 'C');
  assert.equal(scene.leaf.back.ghost, 'D');
});

test('多页连翻：只消费旧/新两端，透印仍按各面的静态规则', () => {
  const long = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H'];
  const scene = buildTurnScene(
    { spread: true, dir: 1, oldIndex: 0, newIndex: 3, oldPages: long, newPages: long },
    { pageW: 300, viewW: 600 }
  );

  assert.deepEqual(names(scene.startFaces), ['A', 'B']);
  assert.deepEqual(names(scene.landingFaces), ['G', 'H']);
  assert.deepEqual(panelNames(scene.panels), ['A', 'H']);
  assert.deepEqual(names([scene.leaf.front, scene.leaf.back]), ['B', 'G']);
  // 正面透印旧右页的下一页（被跳过的 C），背面透印新左页的上一页（F）。
  assert.equal(scene.leaf.front.ghost, 'C');
  assert.equal(scene.leaf.back.ghost, 'F');
});

test('跨章：旧章末页背面为空，新章首页按新章重新配对', () => {
  const oldPages = ['A', 'B'];
  const newPages = ['X', 'Y', 'Z'];
  const forward = buildTurnScene(
    { spread: true, dir: 1, oldIndex: 0, newIndex: 0, oldPages, newPages },
    { pageW: 300, viewW: 600 }
  );

  assert.deepEqual(names(forward.startFaces), ['A', 'B']);
  assert.deepEqual(names(forward.landingFaces), ['X', 'Y']);
  assert.deepEqual(forward.startFaces, staticView(oldPages, 0, 2));
  assert.deepEqual(forward.landingFaces, staticView(newPages, 0, 2));
  assert.equal(forward.leaf.front.ghost, null);
  assert.equal(forward.leaf.back.ghost, null);

  const backward = buildTurnScene(
    { spread: true, dir: -1, oldIndex: 0, newIndex: 0, oldPages, newPages },
    { pageW: 300, viewW: 600 }
  );

  assert.deepEqual(names(backward.startFaces), ['A', 'B']);
  assert.deepEqual(names(backward.landingFaces), ['X', 'Y']);
  assert.deepEqual(backward.startFaces, staticView(oldPages, 0, 2));
  assert.deepEqual(backward.landingFaces, staticView(newPages, 0, 2));
  assert.equal(backward.leaf.front.ghost, null);
  // 新章右页 Y 的背面仍是 Y 的下一页 Z。
  assert.equal(backward.leaf.back.ghost, 'Z');
});

test('没有 turn 时返回 null，缺页时面为空但不抛错', () => {
  assert.equal(buildTurnScene(null), null);
  const scene = buildTurnScene(
    { spread: true, dir: 1, oldIndex: 0, newIndex: 0 },
    { pageW: 300, viewW: 600 }
  );
  assert.deepEqual(names(scene.startFaces), [null, null]);
  assert.deepEqual(names(scene.landingFaces), [null, null]);
  assert.equal(scene.leaf.front.page, null);
  assert.equal(scene.leaf.front.ghost, null);
});
