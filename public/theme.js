const roles = ['background', 'foreground', 'accent', 'red', 'green', 'yellow', 'orange', 'magenta', 'cyan']
const hex = /^#[0-9a-f]{6}$/
const memory = 'hover-appearance'
let system
let current = { theme: 'system', omarchy: null }

function stored() {
  try {
    return JSON.parse(localStorage.getItem(memory)) || current
  } catch {
    return current
  }
}

export function resolveTheme({ theme, omarchy } = {}, systemDark = false) {
  if (theme === 'omarchy' && omarchy?.colors) {
    const colors = Object.fromEntries(roles.filter((r) => hex.test(omarchy.colors[r])).map((r) => [r, omarchy.colors[r]]))
    if (colors.background && colors.foreground && colors.accent) return { mode: omarchy.dark ? 'dark' : 'light', colors }
  }
  if (theme === 'light' || theme === 'dark') return { mode: theme, colors: {} }
  return { mode: systemDark ? 'dark' : 'light', colors: {} }
}

function paint() {
  const { mode, colors } = resolveTheme(current, system.matches)
  const root = document.documentElement
  root.dataset.theme = mode
  for (const role of roles) {
    if (colors[role]) root.style.setProperty('--theme-' + role, colors[role])
    else root.style.removeProperty('--theme-' + role)
  }
}

export function applyTheme(appearance) {
  if (!appearance?.theme) return
  current = { theme: appearance.theme, omarchy: appearance.omarchy || null }
  try {
    localStorage.setItem(memory, JSON.stringify(current))
  } catch {}
  paint()
}

export function startTheme() {
  system = matchMedia('(prefers-color-scheme: dark)')
  current = stored()
  paint()
  system.addEventListener('change', paint)
}
