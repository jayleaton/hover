import { $, icon, option as choice, providers, safe, sw } from './layout.js'
import { verifyAgent } from './connections.js'
import {
  apiChoices,
  canStoreKeys,
  defaultVoice,
  desktopGranted,
  keyVariables,
  localServers,
  modelSuggestions,
  nextPermission,
  otherTools,
  permissionPlan,
  steps,
  voiceChoices,
} from './onboarding.js'

const stepNames = { model: 'Model', voice: 'Voice', access: 'Permissions' }
const actionNames = { use: 'Use', server: 'Use', signin: 'Sign in', review: 'Review' }
const permissionStates = {
  ready: 'Ready',
  missing: 'Not allowed yet',
  connecting: 'Allowed · connecting',
  later: 'Checked later',
}

export function guidedSetup({ send, save, refresh, current, notify, dirty, openConnections }) {
  const root = $('#setup')
  const body = $('#setup-step')
  let step = 'model',
    opened = false,
    busy = false,
    note = null,
    health = null,
    probing = 0,
    showApi = false,
    api = 'gemini',
    server = null,
    login = null,
    voice = null,
    wantsVoice = false,
    prompting = false,
    screen = null,
    asked = new Map(),
    painted = ''

  const button = (act, label, cls = 'soft', value = '', more = '') =>
    `<button type="button" class="${cls}" data-setup="${act}"${value ? ` data-value="${safe(value)}"` : ''} ${more}>${label}</button>`
  const row = (title, detail, actions, badge = '') =>
    `<div class="setup-row"><div><strong>${safe(title)}</strong>${badge}<small>${safe(detail)}</small></div><div class="button-row">${actions}</div></div>`
  const field = (label, placeholder) =>
    `<label class="setup-key">${safe(label)}<input id="setup-key" type="password" autocomplete="off" spellcheck="false" maxlength="2048" placeholder="${safe(placeholder)}"></label>`

  // Without a credential store a typed key has nowhere safe to go.
  function keyEntry(name, service) {
    if (canStoreKeys(current())) return field(service + ' API key', 'Paste key')
    const file = current().isolated_profile ? 'the file set in HOVER_ENV_FILE' : '~/.env'
    return `<p>Hover has no system credential store here. Add <code>${keyVariables[name]}</code> to ${file}, then load it.</p>${button('reload-keys', 'Load keys')}`
  }
  const missingEntry = (name) => !current().keys[name] && !canStoreKeys(current())

  function serverPanel() {
    const { title, url } = localServers[server.id]
    const back = button('server-back', 'Back', 'quiet')
    if (server.models)
      return `<label class="setup-key">${title} model<span class="choice"><select id="setup-model">${server.models.map((id) => choice(id, id)).join('')}</select>${icon('caret-down')}</span></label>
        <div class="setup-foot">${back}${button('server-model', 'Use this model', 'primary')}</div>`
    const entry = canStoreKeys(current())
      ? field(title + ' key', 'Leave empty to use the saved key')
      : '<p>Set <code>LOCAL_API_KEY</code> and <code>LOCAL_BASE_URL</code> in ~/.env first.</p>'
    return `<p>${title} asks for a key. Test key sends it to ${safe(url)} with redirects off. Only test a server you trust.</p>${entry}
      <div class="setup-foot">${back}${button('server-key', 'Test key', 'primary')}</div>`
  }
  function loginPanel() {
    return `<p>Finish signing in to ${login.name === 'claude' ? 'Claude' : 'ChatGPT'} in your browser. The CLI keeps your sign-in on this computer.</p>
      ${login.name === 'claude' ? `<label class="setup-key">One-time code, if your browser shows one<input id="setup-code" type="password" autocomplete="off" spellcheck="false" maxlength="4096"></label>` : ''}
      <div class="setup-foot">${button('login-cancel', 'Cancel sign-in', 'quiet')}${login.name === 'claude' ? button('login-code', 'Send code') : ''}</div>`
  }
  function apiPanel() {
    const chosen = apiChoices.find(({ id }) => id === api)
    return `<div class="setup-api"><div class="setup-options" role="group" aria-label="API provider">${apiChoices
      .map(({ id, title }) => button('api', title, 'soft', id, `aria-pressed="${id === api}"`))
      .join('')}</div>
      ${current().keys[chosen.key] ? `<p>${icon('check-circle')} ${chosen.title} key available.</p>` : keyEntry(chosen.key, chosen.title)}
      <p>For a local model, start Ollama, LM Studio or a CLI proxy, then check again.</p>
      <div class="setup-foot">${button('connections', 'Other endpoints', 'quiet')}${button('api-use', 'Use ' + chosen.title, 'primary', '', missingEntry(chosen.key) ? 'disabled' : '')}</div></div>`
  }
  function modelStep() {
    if (login) return loginPanel()
    if (server) return serverPanel()
    const { prefs } = current()
    const found = modelSuggestions(health, current())
    const others = otherTools(health)
    const rows = found.map((item) =>
      row(
        item.title,
        item.status,
        item.action === 'empty'
          ? ''
          : button(
              item.action,
              actionNames[item.action],
              item.recommended ? 'primary' : 'soft',
              item.id,
              `aria-label="${actionNames[item.action]} ${safe(item.title)}"`,
            ),
        item.recommended ? '<span class="setup-badge">Recommended</span>' : '',
      ),
    )
    const empty = !health
      ? '<p role="status">Looking for tools on this computer…</p>'
      : '<p>No signed-in CLI or local model server found.</p>'
    const open = showApi || (health && !found.length)
    return `${rows.length ? rows.join('') : empty}
      ${others.length ? `<p>Also found: ${others.join(' and ')}. Hover cannot run tasks on ${others.length > 1 ? 'those sign-ins' : 'that sign-in'}. Use a Google API key for Gemini.</p>` : ''}
      ${prefs.local_only ? '<p>Device only is on, so cloud models stay off.</p>' : open ? apiPanel() : ''}
      <div class="setup-foot">${prefs.local_only || open ? '' : button('other', 'Use an API key or local model instead', 'quiet')}
        ${button('probe', `${icon('arrow-clockwise')} Check again`, 'quiet')}
        ${button('keep', current().needs ? 'Choose later' : `Keep ${safe(providers[prefs.vessel])}`, 'quiet push')}</div>`
  }
  function voiceStep() {
    const { prefs, keys } = current()
    const foot = (next) =>
      `<div class="setup-foot">${button('back', 'Back', 'quiet')}${button('voice-skip', 'Skip voice for now', next ? 'quiet push' : 'primary push')}${next}</div>`
    if (prefs.local_only) return `<p>Device only is on, so voice stays off.</p>${foot('')}`
    const chosen = voiceChoices.find(({ id }) => id === voice)
    const ready = !!keys[chosen.key]
    return `<div class="setup-options voices" role="group" aria-label="Voice service">${voiceChoices
      .map(({ id, key, title, hint }) =>
        button(
          'voice',
          `<b>${title}</b><small>${hint}</small><small>${keys[key] ? 'API key available' : 'Needs an API key'}</small>`,
          'soft',
          id,
          `aria-pressed="${id === voice}"`,
        ),
      )
      .join('')}</div>
      ${ready ? `<p>${icon('check-circle')} ${chosen.service} API key available.</p>` : keyEntry(chosen.key, chosen.service)}
      ${chosen.agent && !prefs.agent_id ? '<p>Continuing creates a private agent with six local tools in your Fish Audio account. Recording stays off.</p>' : ''}
      <p>Calls start only when you start them. The service bills connected time.</p>
      ${foot(button('voice-use', 'Use ' + chosen.title, 'primary', '', missingEntry(chosen.key) ? 'disabled' : ''))}`
  }
  const plan = () => permissionPlan(current(), wantsVoice)
  const sharing = () => screen ?? (!!current().prefs.screen || desktopGranted(current()))
  function accessStep() {
    const items = plan()
    const waiting = items.find((item) => item.ask && asked.get(item.kind) === 'waiting')
    const rows = items.map((item) => {
      const active = item === waiting
      const actions = !item.ask
        ? item.state === 'ready'
          ? icon('check-circle', 'setup-ready')
          : ''
        : `<button type="button" class="soft" data-perm="${item.kind}" aria-label="Open settings for ${item.title}">Open settings ${icon('arrow-square-out')}</button>${active ? button('next-permission', 'Check next', 'soft') : ''}`
      const status = item.hint && item.state !== 'ready' ? item.hint : permissionStates[item.state]
      return row(item.title, active ? 'Allow Hover in the system prompt. This updates automatically.' : status, actions)
    })
    const stale =
      current().can_reveal && items.some(({ kind, ask }) => ask && ['accessibility', 'monitor'].includes(kind))
    const desktop = current().supports?.desktop_control !== false
    return `${desktop ? '' : '<p>Desktop control is unavailable in this session. Chat, research and voice still work.</p>'}
      ${rows.join('')}
      ${stale ? `<p>Already on? Remove the old Hover entry, then add this copy. <button type="button" class="quiet" data-action="reveal-app">Show Hover</button></p>` : ''}
      ${desktop ? sw('setup-screen', 'Read the active window', 'Share window titles and control labels with your model. Images stay off.', sharing()) : ''}
      <div class="setup-foot">${button('back', 'Back', 'quiet')}${button('finish', 'Finish setup', 'primary push')}</div>`
  }

  const titles = {
    model: 'Choose what runs your tasks',
    voice: 'Set up Voice?',
    access: 'Permissions',
  }
  const views = { model: modelStep, voice: voiceStep, access: accessStep }
  function paint() {
    const html = `<ol class="setup-steps" aria-label="Setup progress">${steps
      .map((name, i) => `<li${name === step ? ' aria-current="step"' : ''}>${i + 1}. ${stepNames[name]}</li>`)
      .join('')}</ol>
      <h3 id="setup-heading" tabindex="-1">${titles[step]}</h3>${views[step]()}
      ${note ? `<p class="setup-note" role="${note.bad ? 'alert' : 'status'}" data-tone="${note.bad ? 'bad' : 'neutral'}">${safe(note.text)}</p>` : ''}`
    body.inert = busy && !login
    $('#setup [data-action=skip]').disabled = busy
    // Settings events repeat. Leave a half-typed key alone when nothing changed.
    if (html === painted) return
    const held = body.contains(document.activeElement) ? document.activeElement : null
    const { setup, value } = held?.dataset || {}
    body.innerHTML = painted = html
    if (!held) return
    const next = held.id
      ? body.querySelector('#' + held.id)
      : [...body.querySelectorAll('[data-setup]')].find((b) => b.dataset.setup === setup && b.dataset.value === value)
    ;(next || $('#setup-heading')).focus({ preventScroll: true })
  }
  function go(next) {
    step = next
    note = null
    server = null
    if (next === 'voice') voice ??= defaultVoice(current())
    if (next === 'access') asked = new Map()
    paint()
    $('#setup-heading').focus({ preventScroll: true })
    root.scrollIntoView({ block: 'nearest' })
  }
  async function probe(force = false) {
    const id = ++probing
    try {
      const found = await send('auth_status', { draft: current().prefs, ...(force ? { refresh: true } : {}) })
      if (id === probing) health = found
    } catch (error) {
      if (id !== probing) return
      health ||= {}
      throw error
    } finally {
      if (id === probing) paint()
    }
  }
  async function act(progress, work) {
    if (busy) return
    busy = true
    note = progress ? { text: progress } : null
    paint()
    try {
      await work()
      if (note?.text === progress) note = null
    } catch (error) {
      note = { text: String(error?.message || error), bad: true }
    } finally {
      busy = false
      paint()
    }
  }
  // Drafts belong to the Connections form. Do not save underneath one.
  async function commit(patch) {
    if (dirty()) throw Error('Save or discard your changes in Connections first.')
    if (Object.entries(patch).some(([key, value]) => current().prefs[key] !== value)) await save(patch)
  }
  async function storeKey(name, value) {
    if (value) {
      await send('key', { name, value, expected: current().settings_id })
      await refresh()
    }
    if (!current().keys[name]) throw Error('Paste an API key to continue.')
  }
  const typed = (id) => {
    const input = $(id)
    const value = input?.value.trim() || ''
    if (input) input.value = ''
    return value
  }
  async function useModel(vessel) {
    await commit({ vessel })
    go('voice')
  }
  async function useServer(id, model) {
    const { url, protocol } = localServers[id]
    await commit({ vessel: 'local', local_url: url, local_protocol: protocol, local_model: model })
    go('voice')
  }
  async function listServer(id) {
    const { url, protocol, title } = localServers[id]
    const { prefs } = current()
    const { models = [] } = await send('list_models', {
      draft: { ...prefs, vessel: 'local', local_url: url, local_protocol: protocol },
    })
    if (!models.length) throw Error(`${title} has no models yet.`)
    if (models.length === 1) return useServer(id, models[0])
    if (prefs.vessel === 'local' && prefs.local_url === url && models.includes(prefs.local_model))
      return useServer(id, prefs.local_model)
    server = { id, models }
  }
  async function signIn(name) {
    const id = crypto.randomUUID()
    login = { id, name }
    paint()
    try {
      await send('login', { id, name, draft: current().prefs })
    } finally {
      login = null
    }
    await probe(true)
    await useModel(name)
  }
  async function useVoice(value) {
    const chosen = voiceChoices.find(({ id }) => id === voice)
    if (dirty()) throw Error('Save or discard your changes in Connections first.')
    await storeKey(chosen.key, value)
    if (chosen.agent) {
      if (!current().prefs.agent_id) {
        await send('agent_setup')
        await refresh()
      }
      await verifyAgent(send, current().prefs.agent_id)
    }
    if (current().prefs.voice !== voice) {
      await send('select_model', { field: 'voice', choice: voice, expected: current().settings_id })
      await refresh()
    }
    wantsVoice = true
    go('access')
  }
  async function finish() {
    const on = current().supports?.desktop_control !== false && sharing()
    await commit({ onboarded: true, screen: on, ...(on ? {} : { pixels: false, thumbnails: false }) })
    notify('Setup complete')
    $('#goal').focus({ preventScroll: true })
  }
  // Runs only on the last step, which a click opened. A new launch starts at
  // the first step, so it can never open a system prompt by itself.
  async function advance() {
    if (step !== 'access' || !root.getClientRects().length || busy || prompting) return
    const kind = nextPermission(plan(), asked)
    if (!kind) return
    prompting = true
    asked.set(kind, 'waiting')
    note = null
    paint()
    try {
      await send('permission', { kind })
    } catch (error) {
      asked.set(kind, 'passed')
      note = { text: String(error?.message || error), bad: true }
    } finally {
      prompting = false
    }
    await refresh()
  }
  const prompts = () => void advance().catch((error) => notify(error, true))

  const actions = {
    use: (id) => act('', () => useModel(id)),
    keep: () => go('voice'),
    review: () => openConnections('planner'),
    connections: () => openConnections('planner'),
    signin: (id) => act('', () => signIn(id)),
    probe: () => act('Checking this computer…', () => probe(true)),
    other() {
      showApi = true
      paint()
    },
    api(id) {
      api = id
      note = null
      paint()
    },
    'api-use'() {
      const { id, key } = apiChoices.find((item) => item.id === api)
      const value = typed('#setup-key')
      return act('Saving…', async () => {
        await storeKey(key, value)
        await useModel(id)
      })
    },
    'reload-keys': () =>
      act('Loading keys…', async () => {
        await send('reload_keys', { expected: current().settings_id })
        await refresh()
      }),
    server: (id) =>
      act('Looking up models…', async () => {
        const { url, protocol, probe: name } = localServers[id]
        if (!health?.local_servers?.[name]?.key_required) return listServer(id)
        // The key is bound to a saved address, so save that first.
        await commit({ local_url: url, local_protocol: protocol })
        if (current().local_key_tested) return listServer(id)
        server = { id }
      }),
    'server-back'() {
      server = null
      note = null
      paint()
    },
    'server-key'() {
      const value = typed('#setup-key')
      const { id } = server
      return act('Testing key…', async () => {
        await send('local_key', { action: 'test', value, expected: current().settings_id })
        await refresh()
        await listServer(id)
      })
    },
    'server-model'() {
      const model = $('#setup-model').value
      const { id } = server
      return act('', () => useServer(id, model))
    },
    voice(id) {
      voice = id
      note = null
      paint()
    },
    async 'voice-use'() {
      const value = typed('#setup-key')
      const agent = voice === 'fish'
      await act(agent ? 'Checking your private agent…' : 'Saving…', () => useVoice(value))
      prompts()
    },
    'voice-skip'() {
      wantsVoice = false
      go('access')
      prompts()
    },
    back: () => go(steps[steps.indexOf(step) - 1]),
    'next-permission'() {
      for (const [kind, state] of asked) if (state === 'waiting') asked.set(kind, 'passed')
      paint()
      prompts()
    },
    finish: () => act('Saving…', finish),
  }
  root.addEventListener('click', (e) => {
    const b = e.target.closest('[data-setup]')
    if (!b || b.disabled || !e.isTrusted) return
    const { setup, value } = b.dataset
    if (login && setup === 'login-cancel')
      return void send('login_control', { id: login.id, action: 'cancel' }).catch((error) => notify(error, true))
    if (login && setup === 'login-code')
      return void send('login_control', { id: login.id, action: 'code', code: typed('#setup-code') }).catch((error) =>
        notify(error, true),
      )
    if (!busy) void actions[setup]?.(value)
  })
  root.addEventListener('change', (e) => {
    if (e.target.id !== 'setup-screen') return
    screen = e.target.checked
    paint()
  })
  const active = () => !!current()?.prefs && !current().prefs.onboarded
  function discover() {
    probe().catch((error) => {
      note = { text: String(error?.message || error), bad: true }
      paint()
    })
  }
  return {
    update() {
      if (!active()) {
        opened = showApi = wantsVoice = false
        step = 'model'
        health = note = server = voice = screen = null
        return
      }
      paint()
      if (!opened) {
        opened = true
        discover()
      } else prompts()
    },
    // Another page may have changed a sign-in since the last look.
    revisit() {
      if (!active() || !opened || busy) return
      if (step === 'model') discover()
      else prompts()
    },
    reveal: () => root.scrollIntoView({ block: 'start' }),
  }
}
