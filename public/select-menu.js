import { icon, safe } from './layout.js'

const ITEM_HEIGHT = 30
const MENU_PAD = 10
const MAX_MENU_HEIGHT = 316

export function placeSelectMenu({
  rect,
  viewportWidth,
  viewportHeight,
  desiredHeight,
  preferDown = false,
  bottomMargin = 10,
}) {
  const maxWidth = Math.max(120, viewportWidth - 16)
  const width = Math.min(Math.max(Math.ceil(rect.width), 196), maxWidth)
  const left = Math.max(8, Math.min(Math.round(rect.left), Math.round(viewportWidth - width - 8)))
  const spaceBelow = Math.max(0, viewportHeight - rect.bottom - bottomMargin)
  const spaceAbove = Math.max(0, rect.top - 10)
  const openBelow = preferDown || spaceBelow >= 140 || spaceBelow >= spaceAbove
  const cap = Math.min(MAX_MENU_HEIGHT, Math.max(72, desiredHeight || MAX_MENU_HEIGHT))
  if (openBelow) {
    return {
      direction: 'down',
      left,
      width,
      top: Math.round(rect.bottom + 4),
      bottom: null,
      maxHeight: Math.max(72, Math.min(cap, Math.floor(spaceBelow))),
    }
  }
  return {
    direction: 'up',
    left,
    width,
    top: null,
    bottom: Math.round(viewportHeight - rect.top + 4),
    maxHeight: Math.max(72, Math.min(cap, Math.floor(spaceAbove))),
  }
}

export function installSelectMenus({ floating = false, onOpen, onClose } = {}) {
  let activeSelect = null
  let activeMenu = null
  let activeIndex = -1
  let expectedViewportHeight = 0
  let expectedBottomMargin = 10
  let typeQuery = ''
  let typeTimer = 0

  const optionNodes = () => (activeMenu ? [...activeMenu.querySelectorAll('.choice-option')] : [])

  function setHighlight(index, scroll = true) {
    const nodes = optionNodes()
    if (!nodes.length) return
    const next = Math.max(0, Math.min(index, nodes.length - 1))
    if (nodes[next]?.disabled) return
    activeIndex = next
    nodes.forEach((node, i) => node.classList.toggle('active', i === activeIndex))
    if (scroll) nodes[activeIndex]?.scrollIntoView({ block: 'nearest' })
  }

  function moveHighlight(delta) {
    const nodes = optionNodes()
    if (!nodes.length) return
    let idx = activeIndex
    for (let step = 0; step < nodes.length; step++) {
      idx = (idx + delta + nodes.length) % nodes.length
      if (!nodes[idx].disabled) {
        setHighlight(idx)
        return
      }
    }
  }

  function positionMenu() {
    if (!activeSelect || !activeMenu) return
    const rect = activeSelect.getBoundingClientRect()
    if (!rect.width && !rect.height) {
      close({ restore: true })
      return
    }
    const desiredHeight = Math.min(
      MAX_MENU_HEIGHT,
      activeSelect.options.length * ITEM_HEIGHT + MENU_PAD,
    )
    const viewportHeight = Math.max(window.innerHeight, expectedViewportHeight || 0)
    const box = placeSelectMenu({
      rect,
      viewportWidth: window.innerWidth,
      viewportHeight,
      desiredHeight,
      preferDown: floating,
      bottomMargin: expectedBottomMargin,
    })
    activeMenu.style.left = `${box.left}px`
    activeMenu.style.width = `${box.width}px`
    activeMenu.style.maxHeight = `${box.maxHeight}px`
    if (box.direction === 'down') {
      activeMenu.style.top = `${box.top}px`
      activeMenu.style.bottom = ''
    } else {
      activeMenu.style.top = ''
      activeMenu.style.bottom = `${box.bottom}px`
    }
    activeMenu.dataset.direction = box.direction
  }

  function close({ restore = true } = {}) {
    if (!activeSelect) return
    const select = activeSelect
    const menu = activeMenu
    activeSelect = null
    activeMenu = null
    activeIndex = -1
    expectedViewportHeight = 0
    expectedBottomMargin = 10
    typeQuery = ''
    clearTimeout(typeTimer)
    select.removeAttribute('aria-expanded')
    select.closest('.choice')?.classList.remove('choice-open')
    menu?.remove()
    onClose?.({ select, restore })
  }

  function commit(value) {
    if (!activeSelect) return
    const select = activeSelect
    const changed = select.value !== value
    select.value = value
    close({ restore: true })
    select.focus({ preventScroll: true })
    if (changed) {
      select.dispatchEvent(new Event('input', { bubbles: true }))
      select.dispatchEvent(new Event('change', { bubbles: true }))
    }
  }

  function open(select) {
    if (!select || select.disabled || !select.options.length) return
    const switching = !!activeSelect && activeSelect !== select
    if (activeSelect === select) {
      close({ restore: true })
      return
    }
    if (switching) close({ restore: false })

    const rect = select.getBoundingClientRect()
    const desiredHeight = Math.min(
      MAX_MENU_HEIGHT,
      select.options.length * ITEM_HEIGHT + MENU_PAD,
    )
    const hint = onOpen?.({ select, rect, desiredHeight }) || {}
    expectedViewportHeight = hint.viewportHeight || 0
    expectedBottomMargin = hint.bottomMargin ?? 10

    const menu = document.createElement('div')
    menu.className = 'choice-menu'
    menu.setAttribute('role', 'listbox')
    const label = select.getAttribute('aria-label')
    if (label) menu.setAttribute('aria-label', label)
    menu.innerHTML = [...select.options]
      .map((opt, idx) => {
        const selected = opt.value === select.value
        return `<button type="button" class="choice-option${selected ? ' active' : ''}" role="option" data-index="${idx}" data-value="${safe(opt.value)}" aria-selected="${selected}"${opt.disabled ? ' disabled' : ''}><span>${safe(opt.textContent)}</span>${selected ? icon('check') : ''}</button>`
      })
      .join('')

    const host = select.closest('dialog') || document.body
    host.append(menu)
    activeSelect = select
    activeMenu = menu
    activeIndex = Math.max(0, select.selectedIndex)
    select.setAttribute('aria-expanded', 'true')
    select.closest('.choice')?.classList.add('choice-open')
    positionMenu()

    const current = menu.querySelector('.choice-option[aria-selected="true"]')
    current?.scrollIntoView({ block: 'nearest' })

    menu.addEventListener('mousedown', (e) => {
      e.preventDefault()
    })
    menu.addEventListener('mousemove', (e) => {
      const btn = e.target.closest('.choice-option')
      if (!btn || btn.disabled) return
      const idx = Number(btn.dataset.index)
      if (!Number.isNaN(idx) && idx !== activeIndex) setHighlight(idx, false)
    })
    menu.addEventListener('click', (e) => {
      const btn = e.target.closest('.choice-option')
      if (!btn || btn.disabled) return
      commit(btn.dataset.value)
    })
  }

  document.addEventListener(
    'mousedown',
    (e) => {
      if (activeMenu && e.target.closest('.choice-menu') === activeMenu) return
      const select = e.target.closest('.choice > select')
      if (select && e.button === 0) {
        if (select.disabled) return
        e.preventDefault()
        select.focus({ preventScroll: true })
        open(select)
        return
      }
      if (activeSelect) close({ restore: true })
    },
    true,
  )

  document.addEventListener(
    'keydown',
    (e) => {
      if (activeSelect) {
        if (e.key === 'Escape') {
          e.preventDefault()
          e.stopImmediatePropagation()
          const target = activeSelect
          close({ restore: true })
          target.focus({ preventScroll: true })
          return
        }
        if (e.key === 'ArrowDown') {
          e.preventDefault()
          e.stopImmediatePropagation()
          moveHighlight(1)
          return
        }
        if (e.key === 'ArrowUp') {
          e.preventDefault()
          e.stopImmediatePropagation()
          moveHighlight(-1)
          return
        }
        if (e.key === 'Home') {
          e.preventDefault()
          e.stopImmediatePropagation()
          const first = optionNodes().findIndex((node) => !node.disabled)
          if (first >= 0) setHighlight(first)
          return
        }
        if (e.key === 'End') {
          e.preventDefault()
          e.stopImmediatePropagation()
          const nodes = optionNodes()
          for (let i = nodes.length - 1; i >= 0; i--) {
            if (!nodes[i].disabled) {
              setHighlight(i)
              break
            }
          }
          return
        }
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          e.stopImmediatePropagation()
          const node = optionNodes()[activeIndex]
          if (node && !node.disabled) commit(node.dataset.value)
          return
        }
        if (e.key === 'Tab') {
          close({ restore: true })
          return
        }
        if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
          e.preventDefault()
          e.stopImmediatePropagation()
          typeQuery = (typeQuery + e.key).toLowerCase()
          clearTimeout(typeTimer)
          typeTimer = setTimeout(() => {
            typeQuery = ''
          }, 550)
          const nodes = optionNodes()
          const match = nodes.findIndex(
            (node) => !node.disabled && node.textContent.trim().toLowerCase().startsWith(typeQuery),
          )
          if (match >= 0) setHighlight(match)
        }
        return
      }

      const select = document.activeElement?.matches('.choice > select') ? document.activeElement : null
      if (!select || select.disabled || e.ctrlKey || e.metaKey) return
      if ([' ', 'Enter', 'ArrowDown', 'ArrowUp', 'F4'].includes(e.key)) {
        e.preventDefault()
        e.stopImmediatePropagation()
        open(select)
      }
    },
    true,
  )

  window.addEventListener('resize', () => {
    if (activeSelect) positionMenu()
  })
  window.addEventListener('blur', () => {
    if (activeSelect) close({ restore: true })
  })
  document.addEventListener(
    'scroll',
    (e) => {
      if (activeMenu && e.target !== activeMenu && !activeMenu.contains(e.target)) {
        positionMenu()
      }
    },
    true,
  )

  return {
    close,
    isOpen: () => !!activeSelect,
  }
}
