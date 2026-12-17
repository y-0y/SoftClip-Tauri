<script setup lang="ts">
import { ref, onMounted, onUnmounted, watch } from 'vue'
import type { Row } from './data'
const props = defineProps<{
  row: Row
  tall: boolean
  peek: boolean
  read: (id: number, thumb: boolean) => Promise<string>
}>()
const el = ref<HTMLDivElement>(),
  thumb = ref(''),
  full = ref(''),
  visible = ref(false),
  pixels = ref(0),
  thumbWidth = ref(0),
  failed = ref(false)

const observer = new IntersectionObserver(([entry]) => (visible.value = entry.isIntersecting))
const size = new ResizeObserver(([entry]) => {
  const { inlineSize, blockSize } = entry.devicePixelContentBoxSize[0]
  pixels.value = props.tall ? inlineSize : Math.min(inlineSize, blockSize * props.row.width / props.row.height)
})
onMounted(() => {
  observer.observe(el.value!)
  size.observe(el.value!, { box: 'device-pixel-content-box' })
})
onUnmounted(() => {
  observer.disconnect()
  size.disconnect()
})

watch(visible, async (show, _, cleanup) => {
  if (!show) {
    thumb.value = full.value = ''
    thumbWidth.value = 0
    return
  }
  let valid = true
  cleanup(() => (valid = false))
  failed.value = false
  try {
    const src = await props.read(props.row.id, true)
    if (valid) thumb.value = src
  } catch {
    if (valid) failed.value = true
  }
})

// Scrolling past a card should only cost a thumbnail read.
watch(
  () => visible.value && thumbWidth.value > 0 && thumbWidth.value < props.row.width &&
    (props.peek || thumbWidth.value < pixels.value),
  (needed, _, cleanup) => {
    if (!needed || full.value) return
    let valid = true
    const timer = setTimeout(async () => {
      try {
        const src = await props.read(props.row.id, false)
        if (valid) full.value = src
      } catch {
        if (valid) failed.value = true
      }
    }, props.peek ? 0 : 120)
    cleanup(() => {
      valid = false
      clearTimeout(timer)
    })
  },
)
</script>
<template>
  <div class="thumb" :class="{ tall }" ref="el">
    <img v-if="full || thumb" :src="full || thumb" alt="图片预览"
      @load="!full && (thumbWidth = ($event.target as HTMLImageElement).naturalWidth)"
      @error="failed = true" />
    <span v-else-if="failed">无法读取图片</span>
    <div v-if="peek && visible && thumb" class="peek" aria-hidden="true">
      <figure>
        <img :src="full || thumb" alt="" />
        <figcaption>
          <span>{{ row.width }} × {{ row.height }}</span>
          <span v-if="failed">原图加载失败</span>
          <span v-else-if="tall">长图顶部</span>
          <span class="ml-auto">F3 查看原图　Esc 收起</span>
        </figcaption>
      </figure>
    </div>
  </div>
</template>
