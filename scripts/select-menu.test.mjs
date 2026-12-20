import test from 'node:test'
import assert from 'node:assert/strict'
import { placeSelectMenu } from '../public/select-menu.js'

test('Floating widget model dropdown always drops below trigger inside expanded card', () => {
  const box = placeSelectMenu({
    rect: { left: 11, top: 90, bottom: 138, width: 221, height: 48 },
    viewportWidth: 472,
    viewportHeight: 492,
    desiredHeight: 310,
    preferDown: true,
    bottomMargin: 42,
  })
  assert.equal(box.direction, 'down')
  assert.equal(box.top, 142)
  assert.equal(box.bottom, null)
  assert.equal(box.left, 11)
  assert.equal(box.width, 221)
  assert.equal(box.maxHeight, 310)
})

test('Console header model dropdown drops strictly downward below top bar', () => {
  const box = placeSelectMenu({
    rect: { left: 410, top: 14, bottom: 48, width: 210, height: 34 },
    viewportWidth: 1120,
    viewportHeight: 760,
    desiredHeight: 310,
    preferDown: false,
  })
  assert.equal(box.direction, 'down')
  assert.equal(box.top, 52)
  assert.equal(box.bottom, null)
  assert.equal(box.maxHeight, 310)
})

test('Console dropdown near bottom edge flips upward inside viewport instead of clipping', () => {
  const box = placeSelectMenu({
    rect: { left: 60, top: 700, bottom: 736, width: 240, height: 36 },
    viewportWidth: 1120,
    viewportHeight: 760,
    desiredHeight: 250,
    preferDown: false,
  })
  assert.equal(box.direction, 'up')
  assert.equal(box.top, null)
  assert.equal(box.bottom, 64)
  assert.equal(box.maxHeight, 250)
})
