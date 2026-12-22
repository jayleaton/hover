import test from 'node:test'
import assert from 'node:assert/strict'
import {
  canStoreKeys,
  defaultVoice,
  desktopGranted,
  modelSuggestions,
  nextPermission,
  otherTools,
  permissionPlan,
  steps,
} from '../public/onboarding.js'

const prefs = { vessel: 'local', local_url: 'http://127.0.0.1:11434/v1', local_only: false, voice: 'text' }
const accounts = (claude, codex) => ({ accounts: { claude: { state: claude }, codex: { state: codex } } })
const ids = (health, state = {}) =>
  modelSuggestions(health, { prefs: { ...prefs, ...state.prefs }, keys: state.keys }).map(({ id }) => id)

test('Setup moves from model to voice to permissions', () => {
  assert.deepEqual(steps, ['model', 'voice', 'access'])
})

test('Working subscriptions lead, then saved keys, local servers and sign-ins that need attention', () => {
  const health = {
    ...accounts('signed_out', 'subscription'),
    local_servers: {
      cli_proxy: { reachable: true, key_required: true },
      ollama: { reachable: true, models: 2 },
      lm_studio: { reachable: false },
    },
  }
  const found = modelSuggestions(health, { prefs, keys: { google: true } })
  assert.deepEqual(
    found.map(({ id, action }) => [id, action]),
    [['codex', 'use'], ['gemini', 'use'], ['ollama', 'server'], ['cliproxy', 'server'], ['claude', 'signin']],
  )
  assert.deepEqual(found.map(({ recommended }) => recommended), [true, false, false, false, false])
  assert.equal(found[0].status, 'detected · signed in')
})

test('The current model wins a tie and only working options are recommended', () => {
  const both = accounts('subscription', 'subscription')
  assert.deepEqual(ids(both), ['claude', 'codex'])
  assert.deepEqual(ids(both, { prefs: { vessel: 'codex' } }), ['codex', 'claude'])
  const [review] = modelSuggestions(accounts('api_key', 'missing'), { prefs })
  assert.equal(review.action, 'review')
  assert.equal(review.recommended, false)
  assert.deepEqual(ids(accounts('missing', 'missing')), [])
  assert.deepEqual(ids(null), [])
})

test('Device only offers local servers and no cloud account or key', () => {
  const health = { ...accounts('subscription', 'subscription'), local_servers: { ollama: { reachable: true, models: 1 } } }
  assert.deepEqual(ids(health, { prefs: { local_only: true }, keys: { google: true } }), ['ollama'])
  assert.deepEqual(ids({ ...health, offline: true }), ['ollama'])
})

test('Tools Hover cannot run on are named without becoming a choice', () => {
  const health = { tools: { gemini: true, agy: true, claude: true } }
  assert.deepEqual(otherTools(health), ['Gemini CLI', 'Antigravity CLI'])
  assert.deepEqual(ids(health), [])
  assert.deepEqual(otherTools(null), [])
})

test('Voice starts from the saved service, then an available key', () => {
  assert.equal(defaultVoice({ prefs: { voice: 'fish' }, keys: { google: true } }), 'fish')
  assert.equal(defaultVoice({ prefs, keys: { fish: true } }), 'fish_realtime')
  assert.equal(defaultVoice({ prefs }), 'gemini')
  assert(canStoreKeys({}))
  assert(!canStoreKeys({ supports: { credential_store: false } }))
  assert(!canStoreKeys({ supports: { credential_store: true }, isolated_profile: true }))
})

const on = (platform, permissions = {}, desktop_control = true) => ({ supports: { platform, desktop_control }, permissions })
const asks = (state, voice) => permissionPlan(state, voice).filter(({ ask }) => ask).map(({ kind }) => kind)

test('Each system is asked only for what it can grant', () => {
  assert.deepEqual(asks(on('macos'), false), ['accessibility', 'monitor', 'capture'])
  assert.deepEqual(asks(on('macos'), true), ['accessibility', 'monitor', 'capture', 'microphone'])
  assert.deepEqual(asks(on('macos', { accessibility: true, monitor_allowed: true, capture: true }), false), [])
  assert.deepEqual(asks(on('linux'), true), ['accessibility'])
  assert.equal(permissionPlan(on('linux'), true).at(-1).state, 'later')
  assert.deepEqual(asks(on('windows'), true), [])
  assert.deepEqual(permissionPlan(on('linux', {}, false), false), [])
  assert(desktopGranted(on('macos', { accessibility: true, monitor_allowed: true })))
  assert(!desktopGranted(on('macos', { accessibility: true })))
  assert(!desktopGranted(on('linux', { accessibility: true, monitor: true }, false)))
})

test('The next prompt waits for a grant or an explicit move on, and never repeats', () => {
  const permissions = {}
  const asked = new Map()
  const next = () => nextPermission(permissionPlan(on('macos', permissions), true), asked)
  assert.equal(next(), 'accessibility')
  asked.set('accessibility', 'waiting')
  assert.equal(next(), null)
  permissions.accessibility = true
  assert.equal(next(), 'monitor')
  asked.set('monitor', 'waiting')
  asked.set('monitor', 'passed')
  assert.equal(next(), 'capture')
  permissions.capture = permissions.microphone = true
  assert.equal(next(), null)
})
