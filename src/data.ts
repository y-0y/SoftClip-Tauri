import { invoke, isTauri } from '@tauri-apps/api/core'
import lake from './lake.png'
import note from './demo-note.png'
import wide from '../src-tauri/assets/demo-wide.png'
import tall from '../src-tauri/assets/demo-portrait.png'
import alpha from '../src-tauri/assets/demo-transparent.png'
export type Row = {
  id: number
  time: number
  pinned: boolean
  width: number
  height: number
  text: string
  count: number
  bytes: number
}
export type Prefs = {
  WelcomeDone: boolean
  EverEnabled: boolean
  Recording: boolean
  AutoPaste: boolean
  Shortcut: string
  Exclusions: string[]
}
export type Info = {
  prefs: Prefs
  preview: boolean
  paste: boolean
  theme: string
  view: string
  sticker?: number
  image?: string
  snapshot?: boolean
  locked?: boolean
}
export type Page = { rows: Row[]; more: boolean; errors?: boolean }
export type Stats = { count: number; pinned: number; bytes: number; folder: string }
export const desktop = isTauri()
const params = new URLSearchParams(location.search)
export const start = (): Promise<Info> =>
  desktop
    ? invoke('init')
    : Promise.resolve({
        view: params.get('view') || 'history',
        theme: params.get('theme') || 'system',
        preview: true,
        paste: false,
        prefs: defaults(),
      })
export function defaults(): Prefs {
  return {
    WelcomeDone: true,
    EverEnabled: true,
    Recording: true,
    AutoPaste: false,
    Shortcut: 'Ctrl+Alt+V',
    Exclusions: ['keepassxc.exe'],
  }
}
export function samples() {
  const text = [
    '周五下午三点开设计评审会，记得带上新版原型。',
    '',
    'https://github.com/topics/clipboard-manager',
    '整理本周的设计反馈，更新交互说明。',
    '旅行清单｜相机、备用电池、读卡器，还有那本没看完的书。',
    '沿着湖边的步道往北走，穿过一片松林，就能看见山顶的第一束光。清晨的风很轻，水面倒映着远处的雪山。'.repeat(4) + '尾部目标',
    '',
    'https://www.figma.com/community',
    '   ',
    'A\r\n中\ne\u0301 👨‍👩‍👧‍👦 🇨🇳',
    '',
    '',
    '下周实验安排\n先锁定当前数据，再核对图表色标。\n补写结论与局限，完成后同步实验记录。',
    'x'.repeat(65536),
    '<script>alert(1)</script>',
  ]
  const pictures: Record<number, [string, number, number]> = {
    2: [lake, 2172, 724],
    7: [note, 1020, 1656],
    11: [alpha, 220, 220],
    12: [wide, 640, 360],
    16: [tall, 360, 460],
  }
  const segmenter = new Intl.Segmenter('zh', { granularity: 'grapheme' })
  let items = Array.from({ length: 115 }, (_, index) => {
    const id = index + 1,
      body = text[index] ?? '设计记录 ' + id + ' · 第 ' + Math.ceil(id / 10) + ' 组版式校对'
    const [image, width, height] = pictures[id] || ['', 0, 0]
    const minutes = [0, 3, 12, 1440][index] ?? 1440 + index * 310
    return {
      id,
      time: Date.now() - minutes * 60000,
      pinned: [5, 6, 11].includes(id),
      width,
      height,
      image,
      body,
      text: body,
      count: Array.from(segmenter.segment(body)).length,
      bytes: new TextEncoder().encode(body).length,
    }
  })
  let folder = '内存样例',
    clipboard = ''
  function read(id: number) {
    const r = items.find((x) => x.id === id)!
    return r.image || r.body
  }
  return {
    read,
    stats: () => ({
      folder,
      count: items.length,
      pinned: items.filter((x) => x.pinned).length,
      bytes: items.reduce((n, x) => n + x.bytes + x.width * x.height, 0),
    }),
    move() {
      folder = '模拟位置 / SoftClip History'
    },
    clear(all: boolean) {
      const ids = items.filter((r) => all || !r.pinned).map((r) => r.id)
      items = items.filter((r) => !all && r.pinned)
      return ids
    },
    batch(ids: number[], pin: boolean | null) {
      if (pin && items.filter((r) => r.pinned || ids.includes(r.id)).length > 100)
        throw Error('固定项上限为 100 条，整批未修改。')
      if (pin === null) items = items.filter((r) => !ids.includes(r.id))
      else for (const item of items) if (ids.includes(item.id)) item.pinned = pin
    },
    copy(ids: number[]) {
      clipboard = ids.map(read).join('\r\n')
      return clipboard.length > 0
    },
    list(q: { kind: number; pinned: boolean; text: string; since: number; offset: number; take: number }) {
      const matches = items.filter(
        (r) =>
          (!q.kind || q.kind === (r.width ? 2 : 1)) &&
          (!q.pinned || r.pinned) &&
          r.time >= q.since &&
          (!q.text || (!r.width && r.body.toUpperCase().includes(q.text.toUpperCase()))),
      )
      const end = q.offset + q.take
      return {
        more: matches.length > end,
        rows: matches.slice(q.offset, end).map((r) => {
          const start = Math.max(0, r.body.toUpperCase().indexOf(q.text.toUpperCase()) - 8)
          const body = r.body.slice(start, start + 180).trim()
          return {
            ...r,
            text: (start ? '…' : '') + (body || '空白文字') + (r.body.length > start + 180 ? '…' : ''),
          }
        }),
      }
    },
  }
}
