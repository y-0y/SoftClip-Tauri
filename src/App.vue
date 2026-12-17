<script setup lang="ts">
import { computed, nextTick, onMounted, reactive, ref, shallowRef, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import {
  Link2,
  LayoutGrid,
  List,
  Layers,
  FileText,
  Image,
  Pin,
  PinOff,
  SlidersHorizontal,
  Square,
  SquareCheck,
  Settings,
  Search,
  X,
  Copy,
  Download,
  Maximize2,
  Minimize2,
  Ellipsis,
  CornerDownLeft,
  ArrowLeft,
  Trash2,
  Eye,
  Check,
  PanelsTopLeft,
  FolderOpen,
  ChevronRight,
  ClipboardList,
} from 'lucide-vue-next'
import { desktop, defaults, samples, start, type Row, type Info, type Page, type Stats } from './data'
import Thumbnail from './Thumbnail.vue'
const categories = ['全部记录', '文字', '图片', '已固定'],
  icons = [Layers, FileText, Image, Pin]
const periods = ['不限', '今天', '近 7 天', '近 30 天'],
  tabs = ['操作习惯', '记录与隐私', '存储空间']
const help = [
  ['聚焦搜索', 'Ctrl + K / Ctrl + F'],
  ['切换记录', '← / ↑ / ↓ / →'],
  ['已加载首尾', 'Home / End'],
  ['查看原文或原图', 'F3'],
  ['取回记录', 'Enter'],
  ['仅复制', 'Ctrl + Enter'],
  ['删除记录', 'Delete'],
  ['打开设置', 'Ctrl + ,'],
  ['返回或收起', 'Esc'],
]
const p = ref(defaults()),
  preview = ref(true),
  paste = ref(false),
  loaded = ref(false),
  sticker = ref(''),
  floating = ref('')
let mock: ReturnType<typeof samples> | undefined
const page = ref('history'),
  tab = ref(0),
  menu = ref(''),
  menuPos = ref<{ left: number; top: number } | null>(null),
  moreMenu = ref<HTMLElement>(),
  multi = ref(false),
  picked = ref<number[]>([]),
  active = ref(0)
const filter = reactive({ kind: 0, pinned: false, period: 0 }),
  draft = reactive({ ...filter }),
  query = ref('')
const layout = computed(() => filter.kind === 2 ? 'gallery' : 'history')
const compact = reactive({ gallery: false, history: false })
const firstPages = new Map<string, Page>()
const rows = shallowRef<Row[]>([]),
  more = ref(false),
  loading = ref(false),
  busy = ref(false),
  failure = ref(''),
  notice = ref('')
const search = ref<HTMLInputElement>(),
  list = ref<HTMLElement>(),
  full = ref(''),
  zoom = ref(false),
  detail = ref<HTMLElement>()
const folder = ref<Stats>(),
  rule = ref(''),
  recordKey = ref(false),
  dialog = ref<HTMLDialogElement>(),
  question = ref(''),
  confirmText = ref('')
const now = ref(Date.now()),
  date = (time: number) => new Date(time).toLocaleString('zh-CN')
setInterval(() => (now.value = Date.now()), 30000)
const current = computed(() => rows.value.find((r) => r.id === active.value))
const peek = ref(0)
let peekTimer: number
function schedulePeek(id: number, e: PointerEvent) {
  if (e.pointerType !== 'mouse' || multi.value || menu.value || e.buttons) return
  peekTimer = window.setTimeout(() => (peek.value = id), 250)
}
function dismissPeek() {
  clearTimeout(peekTimer)
  peek.value = 0
}
const selected = computed(() =>
  multi.value ? rows.value.filter((r) => picked.value.includes(r.id)) : current.value ? [current.value] : [],
)
const pinAll = computed(() => selected.value.every((r) => r.pinned))
const mergeReason = computed(() =>
  selected.value.some((r) => r.width)
    ? '仅支持纯文字'
    : selected.value.reduce((n, r) => n + r.bytes + 2, -2) > 65536
      ? '超过 64 KiB'
      : '',
)
const state = computed(() => (!p.value.EverEnabled ? '未启用' : p.value.Recording ? '记录中' : '已暂停'))
const disabled = computed(() => busy.value || loading.value || !selected.value.length)
const num = (n: number) => n.toLocaleString('en-US')
const isTall = (r: Row) => r.height > r.width * 1.5
const isLink = (r: Row) => /^https?:\/\/\S+$/i.test(r.text)
const meta = (r: Row) =>
  r.width ? '图片 · ' + num(r.width) + ' × ' + num(r.height) + ' 像素' : '文字 · ' + num(r.count) + ' 个字符'
function age(t: number) {
  const m = Math.floor((now.value - t) / 60000)
  return m < 1
    ? '刚刚'
    : m < 60
      ? m + ' 分钟前'
      : m < 1440
        ? Math.floor(m / 60) + ' 小时前'
        : m < 2880
          ? '昨天'
          : Math.floor(m / 1440) + ' 天前'
}
let timer: number,
  version = 0,
  visit = 0,
  anchor = 0,
  composing = false,
  confirmAction: () => void
function tell(msg: unknown) {
  notice.value = String(msg)
  clearTimeout(timer)
  timer = window.setTimeout(() => (notice.value = ''), 3600)
}
const job = <T,>(action: object) => invoke<T>('job', { action })
async function run(fn: () => Promise<void>) {
  if (busy.value) return
  const v = visit
  busy.value = true
  menu.value = ''
  try {
    await fn()
  } catch (e) {
    if (v === visit) tell(e)
  } finally {
    if (v === visit) busy.value = false
  }
}
function toggleMulti(on: boolean) {
  multi.value = on
  picked.value = []
  anchor = 0
  menu.value = ''
}
function resetFilter() {
  Object.assign(filter, { kind: 0, pinned: false, period: 0 })
}
function category(i: number) {
  if (i === 0) resetFilter()
  else if (i === 3) filter.pinned = !filter.pinned
  else filter.kind = filter.kind === i ? 0 : i
  menu.value = ''
}
function isOn(i: number) {
  return i === 3
    ? filter.pinned
    : i === 0
      ? !filter.kind && !filter.pinned && !filter.period
      : filter.kind === i
}
function showFilter() {
  Object.assign(draft, filter)
  menu.value = menu.value === 'filter' ? '' : 'filter'
}
function focusSearch() {
  nextTick(() => {
    search.value?.focus()
    search.value?.select()
  })
}
function reveal(focusList = false) {
  nextTick(() => {
    if (page.value !== 'history') return
    if (focusList) list.value?.focus({ preventScroll: true })
    document.getElementById('item-' + active.value)?.scrollIntoView({ block: 'nearest' })
  })
}
async function load(append = false, reset = false) {
  if (!loaded.value || !p.value.WelcomeDone) return
  // Initial load, capture and edits replace the history snapshot.
  if (!append && !reset) firstPages.clear()
  const n = ++version
  loading.value = true
  failure.value = ''
  const from = new Date()
  from.setHours(0, 0, 0, 0)
  from.setDate(from.getDate() - [0, 0, 6, 29][filter.period])
  const q = {
    op: 'list',
    kind: filter.kind,
    pinned: filter.pinned,
    text: query.value,
    since: filter.period ? from.getTime() : 0,
    offset: append ? rows.value.length : 0,
    take: append || reset ? 50 : Math.max(50, rows.value.length),
  }
  try {
    const key = !append && !q.text && !q.since && q.take === 50 ? `${q.kind}:${q.pinned}` : ''
    const data: Page = firstPages.get(key) ?? (mock ? mock.list(q) : await job<Page>(q))
    if (n !== version) return
    if (key && !data.errors) firstPages.set(key, data)
    const previous = rows.value
    rows.value = append
      ? [...rows.value, ...data.rows.filter((r) => !rows.value.some((x) => x.id === r.id))]
      : data.rows
    more.value = data.more
    picked.value = picked.value.filter((id) => rows.value.some((r) => r.id === id))
    if (!current.value) {
      // Follow the next surviving neighbour, or the preceding one at the end of the list.
      const index = reset ? -1 : previous.findIndex((r) => r.id === active.value)
      let next = rows.value[0]
      if (index >= 0) {
        const ids = new Set(rows.value.map((r) => r.id))
        next = previous.slice(index + 1).find((r) => ids.has(r.id))
          ?? previous.slice(0, index).reverse().find((r) => ids.has(r.id))
          ?? next
      }
      active.value = next?.id || 0
      if (page.value === 'detail') back()
    }
    if (reset) list.value?.scrollTo(0, 0)
    if (!append) reveal()
    if (data.errors) tell('部分历史无法解密，其他记录仍可用。')
  } catch (e) {
    if (n === version) {
      failure.value = String(e)
      rows.value = []
      active.value = 0
      more.value = false
      if (page.value === 'detail') back()
    }
  } finally {
    if (n === version) loading.value = false
  }
}
let debounce: number
watch(
  [loaded, query, () => filter.kind, () => filter.pinned, () => filter.period],
  ([ready, text, kind, pinned, period], [wasReady, , oldKind, oldPinned, oldPeriod]) => {
    if (!ready || !wasReady) return
    toggleMulti(false)
    clearTimeout(debounce)
    if (!text || kind !== oldKind || pinned !== oldPinned || period !== oldPeriod) {
      load(false, true)
      return
    }
    loading.value = true
    version++
    debounce = window.setTimeout(() => load(false, true), 95)
  },
)
function moreRows() {
  if (more.value && !loading.value && !busy.value) return load(true)
}
function onScroll() {
  if (page.value !== 'history') return
  const el = list.value!
  if (el.scrollHeight - el.scrollTop - el.clientHeight <= 80) moreRows()
}
function choose(r: Row, shift = false) {
  active.value = r.id
  menu.value = ''
  if (multi.value) {
    const i = rows.value.findIndex((x) => x.id === anchor),
      j = rows.value.indexOf(r)
    if (shift && i >= 0)
      picked.value = [
        ...new Set([
          ...picked.value,
          ...rows.value.slice(Math.min(i, j), Math.max(i, j) + 1).map((x) => x.id),
        ]),
      ]
    else
      picked.value = picked.value.includes(r.id)
        ? picked.value.filter((id) => id !== r.id)
        : [...picked.value, r.id]
    anchor = r.id
  }
  list.value?.focus({ preventScroll: true })
}
function clampMenu(x: number, y: number, width: number, height: number) {
  const pad = 10,
    gap = 4
  const rawLeft = x + gap + width <= window.innerWidth - pad ? x + gap : x - width - gap
  const rawTop = y + gap + height <= window.innerHeight - pad ? y + gap : y - height - gap
  return {
    left: Math.round(Math.max(pad, Math.min(rawLeft, window.innerWidth - width - pad))),
    top: Math.round(Math.max(pad, Math.min(rawTop, window.innerHeight - height - pad))),
  }
}
function toggleMore() {
  menuPos.value = null
  menu.value = menu.value === 'more' ? '' : 'more'
}
function context(r: Row, e: MouseEvent) {
  if (multi.value) return
  dismissPeek()
  active.value = r.id
  let x = e.clientX,
    y = e.clientY
  if (!x && !y && e.currentTarget instanceof HTMLElement) {
    const rect = e.currentTarget.getBoundingClientRect()
    x = rect.left + Math.min(rect.width - 20, 120)
    y = rect.top + 32
  }
  menuPos.value = clampMenu(x, y, 182, r.width ? 240 : 168)
  menu.value = 'more'
  nextTick(() => {
    const el = moreMenu.value
    if (menu.value === 'more' && menuPos.value && el)
      menuPos.value = clampMenu(x, y, el.offsetWidth, el.offsetHeight)
  })
}
watch(menu, (v) => {
  if (v !== 'more') menuPos.value = null
})
function back(toSearch = page.value !== 'detail') {
  recordKey.value = false
  page.value = 'history'
  full.value = ''
  zoom.value = false
  menu.value = ''
  if (toSearch) focusSearch()
  else reveal(true)
}
const read = (id: number, thumb = false) =>
  mock ? Promise.resolve(mock.read(id)) : job<string>({ op: 'read', id, thumb })
async function inspect() {
  if (page.value === 'detail') {
    back()
    return
  }
  if (disabled.value || multi.value) return
  const id = active.value,
    n = version
  menu.value = ''
  try {
    const body = await read(id)
    if (n === version && id === active.value && page.value === 'history') {
      full.value = body
      page.value = 'detail'
      nextTick(() => detail.value?.focus())
    }
  } catch (e) {
    if (n === version) tell(e)
  }
}
function copy(mode: 'copy' | 'use' | 'merge') {
  if (disabled.value || multi.value !== (mode === 'merge') || (multi.value && mergeReason.value)) return
  const ids = selected.value.map((r) => r.id)
  run(async () => {
    if (mock) {
      mock.copy(ids)
      tell('演示已复制到内存，系统剪贴板未改变。')
    } else await job({ op: 'copy', ids, mode })
  })
}
function ask(label: string, message: string, action: () => void) {
  confirmText.value = label
  question.value = message
  confirmAction = action
  menu.value = ''
  dialog.value?.showModal()
}
function batch(pin: boolean | null) {
  if (disabled.value) return
  const chosen = selected.value,
    ids = chosen.map((r) => r.id)
  const commit = () =>
    run(async () => {
      if (mock) {
        mock.batch(ids, pin)
        if (pin === null) {
          floating.value = ''
          if (desktop) await invoke('prune_demo', { ids })
        }
      } else await job({ op: 'batch', ids, operation: pin === null ? 'delete' : pin ? 'pin' : 'unpin' })
      toggleMulti(false)
      await load()
      if (page.value === 'history') list.value?.focus({ preventScroll: true })
      tell(pin === null ? '已删除所选记录' : pin ? '已固定' : '已取消固定')
    })
  if (pin === null)
    ask(
      '删除',
      '删除 ' +
        ids.length +
        ' 条记录（含 ' +
        chosen.filter((r) => r.pinned).length +
        ' 条已固定）？系统剪贴板不会被清空。',
      commit,
    )
  else if (!pin) ask('取消固定', '取消后将按普通历史清理，过期或超出容量的记录可能立即删除。', commit)
  else commit()
}
async function picture(save: boolean) {
  const id = active.value
  menu.value = ''
  try {
    if (save) {
      if (mock) tell('演示模式，未写入文件。')
      else await invoke('control', { action: { op: 'save', id } })
    } else if (desktop) await invoke('stick', { id })
    else {
      floating.value = await read(id)
      tell('浏览器演示，桌面版使用置顶图窗。')
    }
  } catch (e) {
    tell(e)
  }
}
function applyInfo(info: Info) {
  p.value = info.prefs
  paste.value = info.paste
}
function change(op: string, extra: Record<string, unknown> = {}) {
  run(async () => {
    if (mock) {
      const prefs = p.value
      if (op === 'auto') prefs.AutoPaste = !prefs.AutoPaste
      if (op === 'toggle') prefs.Recording = !prefs.Recording
      if (op === 'consent') {
        prefs.WelcomeDone = true
        prefs.EverEnabled ||= !!extra.enable
        prefs.Recording = !!extra.enable
      }
      if (op === 'shortcut') prefs.Shortcut = String(extra.key)
      if (op === 'rules') {
        const names = (extra.names as string[])
          .map((s) => s.trim().toLowerCase())
          .map((s) => (s.endsWith('.exe') ? s : s + '.exe'))
        if (
          names.length > 32 ||
          names.some(
            (s) => s.length > 70 || s.includes('..') || !/^([\p{L}\p{N}])[\p{L}\p{N} ._()-]*\.exe$/u.test(s),
          )
        )
          throw Error('请输入有效的进程名，最多 32 项。')
        prefs.Exclusions = [...new Set(names)].sort()
      }
    } else applyInfo(await invoke('control', { action: { op, ...extra } }))
    if (op === 'consent') {
      back()
      await load()
    }
    if (op === 'rules') rule.value = ''
    if (op === 'shortcut') recordKey.value = false
  })
}
function toggle() {
  if (!p.value.EverEnabled) {
    toggleMulti(false)
    page.value = 'welcome'
  } else change('toggle')
}
async function stats() {
  folder.value = mock ? mock.stats() : await job<Stats>({ op: 'stats' })
}
function settings(i = 0) {
  menu.value = ''
  page.value = 'settings'
  tab.value = i
  recordKey.value = false
  if (i === 2) run(stats)
}
function clear(all: boolean) {
  ask(
    all ? '清空全部' : '清理普通历史',
    all ? '删除当前库全部记录，包括已固定项？此操作不可撤销。' : '清理所有未固定记录？已固定项将保留。',
    () =>
      run(async () => {
        if (mock) {
          floating.value = ''
          const ids = mock.clear(all)
          if (desktop) await invoke('prune_demo', { ids })
        } else await job({ op: 'clear', all })
        await stats()
        await load()
        tell('已清理当前历史库。')
      }),
  )
}
function move() {
  run(async () => {
    const path = mock ? '模拟位置' : await invoke<string>('control', { action: { op: 'choose' } })
    if (path)
      ask(
        '确认迁移',
        '在 ' + path + ' 下创建 SoftClip History。迁移时暂停记录，核验后切换。原库保留，目标已存在则取消。',
        () =>
          run(async () => {
            if (mock) mock.move()
            else await job({ op: 'move' })
            await stats()
            tell(mock ? '已模拟切换位置。' : '已核验并切换位置，原加密库保留。')
          }),
      )
  })
}
function close() {
  if (desktop) invoke('dismiss')
  else tell('浏览器演示，桌面版将收起窗口。')
}
function key(e: KeyboardEvent) {
  const k = e.key,
    ctrl = e.ctrlKey,
    lower = k.toLowerCase(),
    editing = e.target instanceof HTMLInputElement
  const previewId = peek.value
  dismissPeek()
  if (
    preview.value &&
    ((ctrl && ['c', 'v', 'x', 'insert'].includes(lower)) || (e.shiftKey && ['Delete', 'Insert'].includes(k)))
  )
    e.preventDefault()
  if (e.isComposing || composing || e.keyCode === 229 || dialog.value?.open) return
  if (k === 'Escape') {
    e.preventDefault()
    if (previewId) return
    if (recordKey.value) recordKey.value = false
    else if (floating.value) floating.value = ''
    else if (menu.value) menu.value = ''
    else if (multi.value) toggleMulti(false)
    else if (
      page.value === 'settings' ||
      page.value === 'detail' ||
      (page.value === 'welcome' && p.value.WelcomeDone)
    )
      back()
    else close()
    return
  }
  if (sticker.value) return
  if (busy.value) {
    if (k === 'Enter') e.preventDefault()
    return
  }
  if (recordKey.value) {
    if (k === 'Tab') {
      recordKey.value = false
      return
    }
    e.preventDefault()
    if (['Alt', 'Shift', 'Control'].includes(k) || e.repeat) return
    const mods = [ctrl ? 'Ctrl' : '', e.altKey ? 'Alt' : '', e.shiftKey ? 'Shift' : ''].filter(Boolean)
    if (mods.length >= 2 && !e.metaKey && /^[a-z]$/i.test(k))
      change('shortcut', { key: mods.join('+') + '+' + k.toUpperCase() })
    else tell('请按两个或三个修饰键和一个字母，Esc 取消。')
    return
  }
  if (!['history', 'detail'].includes(page.value)) return
  if (ctrl && k === ',') {
    e.preventDefault()
    toggleMulti(false)
    settings()
    return
  }
  if (ctrl && ['k', 'f'].includes(lower)) {
    e.preventDefault()
    back(true)
    return
  }
  if (k === 'F3') {
    e.preventDefault()
    if (previewId) active.value = previewId
    if (!e.repeat) inspect()
    return
  }
  if (menu.value === 'filter') return
  if (k === 'Enter' && ctrl) {
    e.preventDefault()
    if (!e.repeat) copy('copy')
    return
  }
  if (k === 'Enter' && e.target instanceof HTMLButtonElement) {
    if (e.repeat) e.preventDefault()
    return
  }
  if (k === 'Enter' && !e.altKey && !e.shiftKey) {
    e.preventDefault()
    if (!e.repeat) copy('use')
    return
  }
  if (page.value !== 'history' || menu.value) return
  if (
    !ctrl &&
    !e.altKey &&
    (['ArrowUp', 'ArrowDown'].includes(k) || (!editing && ['Home', 'End', 'ArrowLeft', 'ArrowRight'].includes(k)))
  ) {
    e.preventDefault()
    const i = rows.value.findIndex((r) => r.id === active.value)
    if (i < 0) return
    if (!editing) list.value?.focus({ preventScroll: true })
    const columns = getComputedStyle(list.value!).gridTemplateColumns.split(' ').length
    const step = k === 'ArrowDown' ? columns : k === 'ArrowUp' ? -columns : k === 'ArrowLeft' ? -1 : 1
    if ((k === 'ArrowDown' || k === 'ArrowRight') && i + step >= rows.value.length && more.value) {
      moreRows()?.then(() => {
        active.value = rows.value[Math.min(i + step, rows.value.length - 1)]?.id || active.value
        reveal()
      })
      return
    }
    const j = k === 'Home' ? 0 : k === 'End' ? rows.value.length - 1 : Math.max(0, Math.min(i + step, rows.value.length - 1))
    const row = rows.value[j]
    if (row) {
      active.value = row.id
      if (e.shiftKey && multi.value) choose(row, true)
      reveal()
    }
  } else if (!editing && k === 'Delete') {
    e.preventDefault()
    batch(null)
  } else if (!editing && ctrl && lower === 'c') {
    e.preventDefault()
    copy('copy')
  } else if (multi.value && k === ' ' && current.value && e.target === list.value) {
    e.preventDefault()
    choose(current.value, e.shiftKey)
  }
}
function hide() {
  dismissPeek()
  firstPages.clear()
  loaded.value = false
  visit++
  version++
  clearTimeout(debounce)
  dialog.value?.close()
  menu.value = ''
  recordKey.value = false
  folder.value = undefined
  zoom.value = false
  full.value = ''
  rows.value = []
  query.value = ''
  busy.value = false
  notice.value = ''
  rule.value = ''
  active.value = 0
  page.value = 'history'
  toggleMulti(false)
  resetFilter()
}
async function open(view: string) {
  if (!p.value.WelcomeDone || view === 'welcome') {
    page.value = 'welcome'
    loaded.value = true
    return
  }
  if (view === 'search') query.value = '目标'
  if (view === 'no-match') query.value = '没有这条演示记录'
  if (view === 'text' || view === 'images') filter.kind = view === 'text' ? 1 : 2
  if (view === 'pinned') filter.pinned = true
  loaded.value = true
  if (['settings', 'privacy', 'storage'].includes(view))
    settings(['settings', 'privacy', 'storage'].indexOf(view))
  else focusSearch()
  await load()
  if (mock) {
    if (view === 'history' || view === 'preview-image') active.value = 2
    if (view === 'error') {
      rows.value = []
      failure.value = '历史库不可用，请检查位置和权限。'
    }
    if (view === 'preview-text') active.value = 6
    if (view.startsWith('preview-')) await inspect()
    if (view === 'confirm') batch(null)
  }
}
onMounted(async () => {
  window.addEventListener('blur', dismissPeek)
  window.addEventListener('resize', () => {
    if (menuPos.value) menu.value = ''
  })
  window.addEventListener('keydown', key, true)
  window.addEventListener('compositionstart', () => (composing = true))
  window.addEventListener('compositionend', () => (composing = false))
  window.addEventListener('contextmenu', (e) => e.preventDefault())
  for (const name of ['copy', 'cut', 'paste', 'drop', 'dragstart'])
    window.addEventListener(
      name,
      (e) => {
        if (preview.value || name === 'drop' || name === 'dragstart') e.preventDefault()
      },
      true,
    )
  const info = await start().catch(() => {
    if (desktop) invoke('dismiss')
  })
  if (!info) return
  preview.value = !!info.preview
  const system = matchMedia('(prefers-color-scheme:dark)')
  const theme = () =>
    (document.documentElement.dataset.theme =
      info.theme === 'system' ? (system.matches ? 'dark' : 'light') : info.theme)
  theme()
  system.addEventListener('change', theme)
  if (preview.value) {
    mock = samples()
    now.value = Date.now()
  }
  if (info.sticker) {
    sticker.value = mock ? mock.read(info.sticker) : info.image!
    return
  }
  if (mock) {
    p.value = defaults()
    if (info.view === 'empty') mock.clear(true)
    if (info.view === 'paused') p.value.Recording = false
    if (info.view === 'welcome') p.value.Recording = p.value.EverEnabled = p.value.WelcomeDone = false
  } else {
    applyInfo(info)
    await getCurrentWebviewWindow().listen<{ action: string; info: Info; view: string; ok: boolean }>('panel', ({ payload: e }) => {
      if (e.action === 'hide') hide()
      if (e.action === 'status') applyInfo(e.info)
      if (e.action === 'open') {
        hide()
        applyInfo(e.info)
        open(e.view)
      }
      if (e.action === 'refresh' && loaded.value) {
        load()
        if (tab.value === 2 && page.value === 'settings') run(stats)
      }
      if (e.action === 'error') tell('暂时无法保存历史。')
      if (e.action === 'saved') tell(e.ok ? '已保存完整 PNG。' : '保存失败，请检查位置和权限。')
    })
  }
  if (!info.locked) await open(info.preview ? info.view : 'history')
  if (info.snapshot) {
    await nextTick()
    await document.fonts.ready
    await Promise.allSettled(Array.from(document.images, (img) => img.decode()))
    setTimeout(() => invoke('ready'), 500)
  }
})
</script>
<template>
  <img v-if="sticker" :src="sticker" class="w-full h-full object-contain" alt="桌面贴图" />
  <main
    v-else-if="loaded"
    class="flex h-full flex-col"
    @pointerdown.capture="dismissPeek"
    @click="menu = ''"
    @pointerdown="
      (e) => {
        if (!(e.target as Element).closest('.popup,.trigger')) menu = ''
      }
    "
  >
    <template v-if="page === 'welcome'">
      <section class="welcome">
        <ClipboardList />
        <h1>启用剪贴板记录？</h1>
        <p>
          轻笺会从下一次复制开始，在这台电脑上加密保存文字与图片。普通记录保留 30 天，最多 500
          条。固定项会一直保留。
        </p>
        <p>未标记的密码等敏感内容也可能被记录。可随时暂停，或在设置中排除应用。</p>
        <div class="flex justify-end gap-3">
          <button @click="change('consent', { enable: false })">暂不启用</button
          ><button class="primary" @click="change('consent', { enable: true })">启用记录</button>
        </div>
      </section>
    </template>
    <template v-else>
      <header v-show="page === 'history'">
        <div class="mast flex items-center">
          <div class="brand">
            <svg viewBox="0 0 40 40" aria-hidden="true">
              <path fill="#fdad69" d="M2 11 38 3 19 22Z"/>
              <path fill="#b73c19" d="M13 17 38 3 15 35Z"/>
              <path fill="#f56632" d="M15 35 18 21 38 3 31 29 22 25Z"/>
            </svg>
            轻笺
          </div>
          <label class="search flex items-center"
            ><Search /><input
              v-model="query"
              ref="search"
              placeholder="搜索剪贴板历史"
              spellcheck="false"
              autocomplete="off"
              maxlength="16384"
              aria-label="搜索剪贴板历史"
            />
            <button v-if="query" title="清空搜索" @click="query = ''"><X /></button><kbd>Ctrl</kbd><kbd>K</kbd>
          </label>
          <button class="status" :title="state" @click="toggle">
            <b :class="{ live: p.Recording }" />{{ state }}
          </button>
          <button
            title="设置 (Ctrl+,)"
            @click="toggleMulti(false); settings()"
          >
            <Settings />
          </button>
        </div>
        <nav class="flex items-center">
          <button
            v-for="(label, i) in categories"
            :key="label"
            class="category"
            :class="{ on: isOn(i) }"
            :aria-pressed="isOn(i)"
            :title="label"
            @click="category(i)"
          >
            <component :is="icons[i]" /><span>{{ label }}</span>
          </button>
          <div class="grow" />
          <button
            class="trigger tool"
            title="筛选"
            :class="{ on: filter.period || menu === 'filter' }"
            @click.stop="showFilter"
          >
            <SlidersHorizontal /><span>{{ filter.period ? periods[filter.period] : '筛选' }}</span>
          </button>
          <button class="tool" title="多选" :class="{ on: multi }" @click="toggleMulti(!multi)">
            <SquareCheck v-if="multi" /><Square v-else /><span>多选</span>
          </button>
          <button class="layout-toggle" :title="compact[layout] ? '切换卡片视图' : '切换列表视图'"
            @click="compact[layout] = !compact[layout]; reveal()">
            <LayoutGrid v-if="compact[layout]" /><List v-else />
          </button>
        </nav>
      </header>
      <section v-if="menu === 'filter'" class="popup filters" @click.stop>
        <h3>筛选记录</h3>
        <div class="flex">
          <button
            v-for="(x, i) in categories.slice(0, 3)"
            :key="x"
            :class="{ on: draft.kind === i }"
            @click="draft.kind = i"
          >
            {{ x }}
          </button>
        </div>
        <label><input type="checkbox" v-model="draft.pinned" /> 仅已固定</label>
        <p>最近复制时间</p>
        <div class="flex">
          <button
            v-for="(x, i) in periods"
            :key="x"
            :class="{ on: draft.period === i }"
            @click="draft.period = i"
          >
            {{ x }}
          </button>
        </div>
        <div class="flex justify-between">
          <button
            @click="resetFilter(); menu = ''"
          >
            重置</button
          ><button
            class="primary"
            @click="Object.assign(filter, draft); menu = ''"
          >
            应用
          </button>
        </div>
      </section>
      <div v-show="page === 'history'" class="history flex min-h-0 grow">
        <section class="flex min-w-0 grow flex-col">
          <div v-if="multi" class="batch flex items-center">
            <button @click="picked = rows.map((r) => r.id)">全选已加载</button
            ><span>已选 {{ picked.length }} 条</span><small class="ml-auto">{{ mergeReason }}</small
            ><button @click="toggleMulti(false)">取消</button>
          </div>
          <div v-if="filter.period" class="period">
            {{ periods[filter.period] }} · 最近复制 <button @click="filter.period = 0"><X /></button>
          </div>
          <div
            ref="list"
            class="list grow overflow-auto"
            :class="{ compact: compact[layout], gallery: layout === 'gallery' }"
            tabindex="0"
            role="listbox"
            aria-label="剪贴板历史"
            :aria-multiselectable="multi"
            :aria-activedescendant="active ? 'item-' + active : undefined"
            @scroll="dismissPeek(); if (menuPos) menu = ''; onScroll()"
          >
            <div v-if="!rows.length" class="empty">
              <p>
                {{
                  failure ||
                  (loading
                    ? '正在读取…'
                    : filter.kind === 2 && query
                      ? '关键词只搜索文字，请清空搜索以查看图片。'
                      : query || filter.kind || filter.pinned || filter.period
                        ? '没有符合条件的记录'
                        : p.Recording
                          ? '暂无记录，复制文字或图片后会显示在这里。'
                          : state + '，点击顶部状态以启用记录。')
                }}
              </p>
              <button v-if="failure" @click="load()">重试</button
              ><button
                v-else-if="!loading && (query || filter.kind || filter.pinned || filter.period)"
                @click="query = ''; resetFilter()"
              >
                清空条件
              </button>
            </div>
            <article
              v-for="(r, i) in rows"
              :key="r.id"
              v-memo="[r, i, active === r.id, multi, multi && picked.includes(r.id), peek === r.id, now]"
              :id="'item-' + r.id"
              role="option"
              :aria-selected="multi ? picked.includes(r.id) : r.id === active"
              :class="{
                active: r.id === active,
                chosen: multi ? picked.includes(r.id) : r.id === active,
                picture: r.width,
              }"
              @click="choose(r, $event.shiftKey)"
              @dblclick="!multi && copy('use')"
              @contextmenu.prevent.stop="context(r, $event)"
            >
              <div class="card-head">
                <span class="kind" :class="{ photo: r.width, link: isLink(r) }">
                  <Image v-if="r.width" /><Link2 v-else-if="isLink(r)" /><FileText v-else />
                  {{ r.width ? (isTall(r) ? '长图' : '图片') : isLink(r) ? '链接' : '文字' }}
                </span>
                <small v-if="r.width">{{ num(r.width) }} × {{ num(r.height) }}</small>
                <Pin v-if="r.pinned" class="pinned" aria-label="已固定" />
                <time :title="date(r.time)">{{ age(r.time) }}</time>
                <template v-if="multi">
                  <SquareCheck v-if="picked.includes(r.id)" /><Square v-else />
                </template>
              </div>
              <Thumbnail
                v-if="r.width"
                :row="r"
                :tall="isTall(r)"
                :read="read"
                :peek="peek === r.id"
                @pointerenter="schedulePeek(r.id, $event)"
                @pointerleave="dismissPeek"
              />
              <div v-else class="body" :class="{ url: isLink(r) }">{{ r.text }}</div>
              <div v-if="!r.width" class="card-foot">
                <small>{{ num(r.count) }} 个字符</small>
                <span class="index">{{ String(i + 1).padStart(2, '0') }}</span>
              </div>
            </article>
            <button v-if="more" class="mx-auto" @click="moreRows">加载更多</button>
          </div>
        </section>
      </div>
      <template v-if="page === 'detail' && current">
        <div class="heading">
          <button title="返回 (Esc)" @click="back()"><ArrowLeft /></button><strong>{{ meta(current) }}</strong
          ><small class="ml-auto">{{ age(current.time) }}</small>
          <button v-if="current.width" @click="zoom = !zoom">
            <Minimize2 v-if="zoom" /><Maximize2 v-else />{{ zoom ? '适应窗口' : '原始尺寸' }}
          </button>
        </div>
        <section ref="detail" tabindex="0" class="detail min-h-0 grow overflow-auto">
          <img
            v-if="current.width"
            alt="原图"
            :src="full"
            :class="zoom ? 'max-w-none' : 'w-full h-full object-contain'"
          />
          <pre v-else>{{ full }}</pre>
        </section>
      </template>
      <template v-if="page === 'settings'">
        <div class="heading">
          <button @click="back()" title="返回"><ArrowLeft /></button>
          <h1>设置</h1>
          <small v-if="preview" class="ml-auto">隔离演示 · 仅内存样例</small>
        </div>
        <div class="tabs flex">
          <button v-for="(label, i) in tabs" :key="label" :class="{ on: i === tab }" @click="settings(i)">
            {{ label }}
          </button>
        </div>
        <section class="settings grow overflow-auto">
          <template v-if="tab === 0">
            <div class="option">
              <div>
                打开历史
                <p>使用两个或三个修饰键加一个字母</p>
              </div>
              <button class="border" @click="recordKey = true" @blur="recordKey = false">
                {{ recordKey ? '请按快捷键 · Esc 取消' : p.Shortcut }}
              </button>
            </div>
            <div class="option">
              <div>
                自动回贴
                <p>仅在热键唤出且原窗口有效时尝试一次。Ctrl+Enter 始终仅复制。</p>
              </div>
              <input type="checkbox" aria-label="自动回贴" :checked="p.AutoPaste" @change="change('auto')" />
            </div>
            <h3>键盘快捷键</h3>
            <div class="keys" v-for="[name, key] in help" :key="name">
              {{ name }}<kbd>{{ key }}</kbd>
            </div>
          </template>
          <template v-if="tab === 1">
            <div class="option">
              <div>
                {{ state }}
                <p>只记录新复制的内容，锁屏期间暂停。</p>
              </div>
              <button class="border" @click="toggle">
                {{ p.Recording ? '暂停记录' : p.EverEnabled ? '恢复记录' : '启用记录' }}
              </button>
            </div>
            <h3>排除应用</h3>
            <p>按进程名排除，不区分大小写。未标记的敏感信息仍可能被记录。</p>
            <form class="flex gap-2" @submit.prevent="change('rules', { names: [...p.Exclusions, rule] })">
              <input
                v-model="rule"
                type="text"
                placeholder="例如 notepad.exe"
                autocomplete="off"
                required
                maxlength="70"
              /><button class="primary">添加</button>
            </form>
            <div class="option" v-for="x in p.Exclusions" :key="x">
              {{ x
              }}<button
                :title="'移除 ' + x"
                @click="change('rules', { names: p.Exclusions.filter((v) => v !== x) })"
              >
                <X />
              </button>
            </div>
          </template>
          <template v-if="tab === 2">
            <h3>存储位置</h3>
            <p class="path" :title="folder?.folder">{{ folder?.folder || '正在读取…' }}</p>
            <div class="flex gap-2">
              <button
                class="border"
                @click="
                  mock
                    ? tell('内存样例没有磁盘目录。')
                    : run(async () => {
                        await job({ op: 'reveal' })
                      })
                "
              >
                <FolderOpen />打开目录</button
              ><button class="border" @click="move">更改位置<ChevronRight /></button>
            </div>
            <div class="option">
              <div>
                加密历史
                <p>普通记录最多 500 条，固定项最多 100 条。</p>
              </div>
              <span v-if="folder"
                >{{ folder.count }} 条 · 固定 {{ folder.pinned }} 条<br />{{
                  (folder.bytes / 1048576).toFixed(2)
                }}
                / 256 MiB</span
              >
            </div>
            <div class="option">
              保留已固定项<button class="border" @click="clear(false)">清理普通历史</button>
            </div>
            <div class="option">
              包括所有固定项<button class="danger border" @click="clear(true)">清空全部</button>
            </div>
            <p v-if="busy">正在处理并核验加密历史，请稍候…</p>
          </template>
        </section>
      </template>
      <footer v-if="page !== 'settings'" class="flex items-center">
        <button :disabled="disabled" @click="batch(!pinAll)">
          <PinOff v-if="pinAll && !disabled" /><Pin v-else />{{ pinAll && !disabled ? '取消固定' : '固定' }}
        </button>
        <template v-if="multi">
          <button :disabled="disabled" @click="batch(null)"><Trash2 />删除</button>
          <div class="grow" />
          <button
            class="primary"
            :disabled="disabled || !!mergeReason"
            :title="mergeReason"
            @click="copy('merge')"
          >
            合并复制
          </button>
        </template>
        <template v-else>
          <button class="trigger" :disabled="disabled" @click.stop="toggleMore">
            <Ellipsis />更多
          </button>
          <div class="grow" />
          <div v-if="current?.width" class="image-actions" :class="{ withPaste: paste }">
            <button title="贴到桌面" @click="picture(false)"><PanelsTopLeft /><span>贴到桌面</span></button>
            <button title="另存为" @click="picture(true)"><Download /><span>另存为</span></button>
          </div>
          <button class="inspect" :disabled="disabled" @click="inspect">
            <Eye />{{ page === 'detail' ? '返回' : '预览' }}
          </button>
          <button v-if="paste" :disabled="disabled" title="仅复制 (Ctrl+Enter)" @click="copy('copy')"><Copy />复制</button>
          <button class="primary" :disabled="disabled" @click="copy('use')">
            {{ paste ? '粘贴' : '复制' }}<CornerDownLeft />
          </button>
        </template>
      </footer>
      <div
        v-if="menu === 'more' && current"
        ref="moreMenu"
        class="popup more"
        :style="menuPos ? { left: menuPos.left + 'px', top: menuPos.top + 'px', bottom: 'auto' } : undefined"
      >
        <button @click="inspect">
          <Eye />{{ page === 'detail' ? '返回列表' : current.width ? '查看原图' : '查看原文' }}<kbd>F3</kbd>
        </button>
        <template v-if="current.width"
          ><button @click="picture(false)"><PanelsTopLeft />贴到桌面</button
          ><button @click="picture(true)"><Download /><span>另存为</span></button></template
        >
        <button @click="copy('copy')"><Copy />仅复制</button
        ><button @click="batch(!current.pinned)"><Pin />{{ current.pinned ? '取消固定' : '固定' }}</button>
        <button class="danger" @click="batch(null)"><Trash2 />删除</button>
      </div>
    </template>
    <dialog ref="dialog">
      <h3>{{ confirmText }}</h3>
      <p>{{ question }}</p>
      <div class="flex justify-end gap-3">
        <button autofocus @click="dialog?.close()">取消</button
        ><button
          class="primary"
          @click="dialog?.close(); confirmAction()"
        >
          <Check />{{ confirmText }}
        </button>
      </div>
    </dialog>
    <div v-if="floating" class="float">
      <img :src="floating" alt="贴图演示" /><button title="关闭贴图" @click="floating = ''"><X /></button>
    </div>
    <button v-if="notice" role="status" class="toast" @click="notice = ''">{{ notice }} <X /></button>
  </main>
</template>
