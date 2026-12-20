import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { resolveTheme } from '../public/theme.js'

const tokyo = {
  name: 'Tokyo Night',
  dark: true,
  colors: { background: '#1a1b26', foreground: '#c0caf5', accent: '#7aa2f7', red: '#f7768e' },
}

test('A fixed or system appearance picks a built-in palette', () => {
  assert.deepEqual(resolveTheme({ theme: 'dark' }, false), { mode: 'dark', colors: {} })
  assert.deepEqual(resolveTheme({ theme: 'light' }, true), { mode: 'light', colors: {} })
  assert.equal(resolveTheme({ theme: 'system' }, true).mode, 'dark')
  assert.equal(resolveTheme({ theme: 'system' }, false).mode, 'light')
  assert.equal(resolveTheme(undefined, true).mode, 'dark')
})

test('The Omarchy appearance maps its palette and its light or dark mode', () => {
  const { mode, colors } = resolveTheme({ theme: 'omarchy', omarchy: tokyo }, false)
  assert.equal(mode, 'dark')
  assert.deepEqual(colors, tokyo.colors)
  const light = resolveTheme({ theme: 'omarchy', omarchy: { ...tokyo, dark: false } }, true)
  assert.equal(light.mode, 'light')
})

test('An unusable Omarchy palette falls back to the system appearance', () => {
  assert.deepEqual(resolveTheme({ theme: 'omarchy', omarchy: null }, true), { mode: 'dark', colors: {} })
  const broken = { ...tokyo, colors: { ...tokyo.colors, accent: 'red;}' } }
  assert.deepEqual(resolveTheme({ theme: 'omarchy', omarchy: broken }, false), { mode: 'light', colors: {} })
  const injected = { ...tokyo, colors: { ...tokyo.colors, red: 'url(x)' } }
  assert(!('red' in resolveTheme({ theme: 'omarchy', omarchy: injected }).colors))
})

test('Interface colours are drawn from the theme roles', async () => {
  const css = await readFile(new URL('../public/app.css', import.meta.url), 'utf8')
  const themed = css.replace(/:root(\[data-theme='dark'\])? \{[^}]*--theme-scheme[^}]*\}/g, '')
  const fixed = /\.iris|voice-channel|voice-output|\.resting|\.rest-fold/
  const literals = []
  for (const [, selector, body] of themed.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (fixed.test(selector)) continue
    for (const [decl] of body.matchAll(/[-\w]+\s*:[^;]*/g))
      if (!/^\s*(-webkit-)?mask/.test(decl) && /#[0-9a-f]{3,8}\b|\brgba?\(|(?<![-\w])(white|black)(?![-\w])/i.test(decl))
        literals.push(selector.trim() + ' ' + decl.trim())
  }
  assert.deepEqual(literals, [])
})
