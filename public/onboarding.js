import { desktopAccess } from './access.js'

// Decisions behind the first-launch setup. No DOM and no requests here.
export const steps = ['model', 'voice', 'access']

export const localServers = {
  cliproxy: { probe: 'cli_proxy', title: 'CLI proxy', url: 'http://127.0.0.1:8317/v1', protocol: 'chat' },
  ollama: { probe: 'ollama', title: 'Ollama', url: 'http://127.0.0.1:11434', protocol: 'ollama' },
  studio: { probe: 'lm_studio', title: 'LM Studio', url: 'http://127.0.0.1:1234/v1', protocol: 'chat' },
}

export const keyVariables = {
  google: 'GOOGLE_API_KEY',
  fish: 'FISH_API_KEY',
  openai: 'OPENAI_API_KEY',
  anthropic: 'ANTHROPIC_API_KEY',
}

export const apiChoices = [
  { id: 'gemini', key: 'google', title: 'Google Gemini' },
  { id: 'openai', key: 'openai', title: 'OpenAI' },
  { id: 'anthropic', key: 'anthropic', title: 'Anthropic' },
]

const subscriptions = { claude: 'Claude Code', codex: 'Codex' }
const accountStates = {
  subscription: { rank: 0, status: 'signed in', action: 'use' },
  token: { rank: 0, status: 'OAuth token', action: 'use' },
  signed_out: { rank: 4, status: 'signed out', action: 'signin' },
  api_key: { rank: 5, status: 'uses API billing', action: 'review' },
  other: { rank: 5, status: 'different sign-in method', action: 'review' },
  unavailable: { rank: 5, status: 'sign-in not confirmed', action: 'review' },
}

// Signed-in subscriptions come first, then saved API keys, then local servers.
// Anything that still needs the person's attention follows what already works.
export function modelSuggestions(health, { prefs, keys = {} }) {
  const found = []
  const offline = !!(health?.offline || prefs.local_only)
  if (!offline) {
    for (const [id, title] of Object.entries(subscriptions)) {
      const account = health?.accounts?.[id]
      const known = accountStates[account?.state]
      if (known)
        found.push({
          id,
          title,
          rank: known.rank,
          action: known.action,
          status: ['detected', known.status, account.plan].filter(Boolean).join(' · '),
        })
    }
    for (const { id, key, title } of apiChoices)
      if (keys[key]) found.push({ id, title, rank: 1, action: 'use', status: 'API key available' })
  }
  for (const [id, { probe, title }] of Object.entries(localServers)) {
    const server = health?.local_servers?.[probe]
    if (!server?.reachable) continue
    const count = server.models || 0
    if (server.key_required)
      found.push({ id, title, rank: 3, action: 'server', needsKey: true, status: 'detected · key required' })
    else if (count)
      found.push({
        id,
        title,
        rank: 2,
        action: 'server',
        status: `detected · ${count === 1 ? '1 model' : count + ' models'}`,
      })
    else found.push({ id, title, rank: 6, action: 'empty', status: 'detected · no models yet' })
  }
  const current = (option) =>
    option.id === prefs.vessel ||
    (prefs.vessel === 'local' && localServers[option.id]?.url === prefs.local_url)
  found.sort((a, b) => a.rank - b.rank || current(b) - current(a))
  return found.map(({ rank, ...option }, index) => ({
    ...option,
    recommended: index === 0 && rank <= 2,
  }))
}

// These tools were found, but Hover cannot run tasks on their sign-in.
export function otherTools(health) {
  return [
    ['gemini', 'Gemini CLI'],
    ['agy', 'Antigravity CLI'],
  ]
    .filter(([name]) => health?.tools?.[name])
    .map(([, title]) => title)
}

export const voiceChoices = [
  { id: 'gemini', key: 'google', service: 'Google', title: 'Gemini Live', hint: 'Multilingual conversation' },
  { id: 'fish_realtime', key: 'fish', service: 'Fish Audio', title: 'Fish Audio Realtime', hint: 'Direct speech to speech' },
  {
    id: 'fish',
    key: 'fish',
    service: 'Fish Audio',
    title: 'Fish Audio Live 3',
    hint: 'Full duplex with a private agent',
    agent: true,
  },
]

export function defaultVoice({ prefs, keys = {} }) {
  return (
    voiceChoices.find(({ id }) => id === prefs.voice) ||
    voiceChoices.find(({ key }) => keys[key]) ||
    voiceChoices[0]
  ).id
}

// Hover can only save a typed key where it has a credential store. The
// isolated profile never uses the one that belongs to the default profile.
export const canStoreKeys = ({ supports, isolated_profile: isolated }) =>
  supports?.credential_store !== false && !isolated

const permissionTitles = {
  accessibility: 'Accessibility',
  monitor: 'Input Monitoring',
  capture: 'Screen Recording',
  microphone: 'Microphone',
}

// What each permission needs on this system. Only an item with `ask` opens an
// operating system prompt, or on Linux turns the accessibility bus on.
export function permissionPlan({ supports, permissions = {} }, voice = false) {
  const platform = supports?.platform || 'macos'
  const mac = platform === 'macos'
  const items = []
  const add = (kind, state, ask, hint = '') =>
    items.push({ kind, title: permissionTitles[kind], state, ask: ask && state === 'missing', hint })
  if (supports?.desktop_control !== false) {
    add('accessibility', permissions.accessibility ? 'ready' : 'missing', mac || platform === 'linux')
    add(
      'monitor',
      permissions.monitor ? 'ready' : permissions.monitor_allowed ? 'connecting' : 'missing',
      mac,
    )
    add(
      'capture',
      permissions.capture ? 'ready' : 'missing',
      mac,
      platform === 'linux' ? 'Install grim to share window images.' : '',
    )
  }
  if (voice)
    add(
      'microphone',
      permissions.microphone ? 'ready' : mac ? 'missing' : 'later',
      mac,
      mac ? '' : 'Checked when you start a call. Choose the device in your sound settings.',
    )
  return items
}

export const desktopGranted = ({ supports, permissions }) =>
  supports?.desktop_control !== false && !desktopAccess(permissions).missing.length

// One prompt at a time. `asked` maps a permission to 'waiting' or 'passed'.
// Nothing follows a waiting prompt until its grant lands or the person moves on.
export function nextPermission(items, asked) {
  const missing = items.filter((item) => item.ask)
  if (missing.some(({ kind }) => asked.get(kind) === 'waiting')) return null
  return missing.find(({ kind }) => !asked.has(kind))?.kind || null
}
