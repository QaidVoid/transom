<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'

type Pane = { x: number; y: number; w: number; h: number; hidden?: boolean }

const layouts: { name: string; wedge: string; panes: Pane[] }[] = [
  {
    name: 'Scroller',
    wedge: 'M300 150H0A300 150 0 0 1 40.2 75z',
    panes: [
      { x: -34, y: 0, w: 46, h: 100 },
      { x: 12, y: 0, w: 46, h: 100 },
      { x: 58, y: 0, w: 34, h: 50 },
      { x: 58, y: 50, w: 34, h: 50 },
      { x: 92, y: 0, w: 46, h: 100 },
    ],
  },
  {
    name: 'Tile',
    wedge: 'M300 150 40.2 75A300 150 0 0 1 150 20.1z',
    panes: [
      { x: 58, y: 0, w: 42, h: 25 },
      { x: 0, y: 0, w: 58, h: 100 },
      { x: 58, y: 25, w: 42, h: 25 },
      { x: 58, y: 50, w: 42, h: 25 },
      { x: 58, y: 75, w: 42, h: 25 },
    ],
  },
  {
    name: 'Dwindle',
    wedge: 'M300 150 150 20.1A300 150 0 0 1 300 0z',
    panes: [
      { x: 50, y: 0, w: 50, h: 50 },
      { x: 0, y: 0, w: 50, h: 100 },
      { x: 50, y: 50, w: 25, h: 50 },
      { x: 75, y: 50, w: 25, h: 25 },
      { x: 75, y: 75, w: 25, h: 25 },
    ],
  },
  {
    name: 'Grid',
    wedge: 'M300 150V0A300 150 0 0 1 450 20.1z',
    panes: [
      { x: 0, y: 0, w: 33.4, h: 50 },
      { x: 33.4, y: 0, w: 33.3, h: 50 },
      { x: 66.7, y: 0, w: 33.3, h: 50 },
      { x: 0, y: 50, w: 50, h: 50 },
      { x: 50, y: 50, w: 50, h: 50 },
    ],
  },
  {
    name: 'Monocle',
    wedge: 'M300 150 450 20.1A300 150 0 0 1 559.8 75z',
    panes: [
      { x: 0, y: 0, w: 100, h: 100, hidden: true },
      { x: 0, y: 0, w: 100, h: 100 },
      { x: 0, y: 0, w: 100, h: 100, hidden: true },
      { x: 0, y: 0, w: 100, h: 100, hidden: true },
      { x: 0, y: 0, w: 100, h: 100, hidden: true },
    ],
  },
  {
    name: 'Floating',
    wedge: 'M300 150 559.8 75A300 150 0 0 1 600 150z',
    panes: [
      { x: 3, y: 5, w: 46, h: 54 },
      { x: 25, y: 20, w: 52, h: 62 },
      { x: 60, y: 3, w: 36, h: 42 },
      { x: 7, y: 60, w: 32, h: 36 },
      { x: 65, y: 55, w: 32, h: 40 },
    ],
  },
]

const current = ref(0)
const layout = computed(() => layouts[current.value])
let timer: ReturnType<typeof setInterval> | undefined

function stop() {
  clearInterval(timer)
  timer = undefined
}

function choose(index: number) {
  stop()
  current.value = index
}

onMounted(() => {
  if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return
  timer = setInterval(() => {
    current.value = (current.value + 1) % layouts.length
  }, 2800)
})

onBeforeUnmount(stop)
</script>

<template>
  <figure class="demo">
    <div class="window">
      <svg class="fan" viewBox="-12 -12 624 162" aria-hidden="true">
        <path class="lead" d="M-12 150a312 162 0 0 1 624 0z" />
        <path
          v-for="(entry, index) in layouts"
          :key="entry.name"
          :d="entry.wedge"
          :class="['wedge', `wedge-${index}`, { lit: index === current }]"
          @click="choose(index)"
        />
        <path class="hub" d="M222 150a78 39 0 0 1 156 0z" />
      </svg>
      <div class="crossbar" />
      <div class="area" role="img" :aria-label="`Five windows in the ${layout.name} layout`">
        <span
          v-for="(pane, index) in layout.panes"
          :key="index"
          :class="['pane', `pane-${index}`, { hidden: pane.hidden, focused: index === 1 }]"
          :style="{ left: `${pane.x}%`, top: `${pane.y}%`, width: `${pane.w}%`, height: `${pane.h}%` }"
        />
      </div>
    </div>
    <div class="light" aria-hidden="true" />
    <div class="choices" role="group" aria-label="Layout">
      <button
        v-for="(entry, index) in layouts"
        :key="entry.name"
        type="button"
        :aria-pressed="index === current"
        @click="choose(index)"
      >
        {{ entry.name }}
      </button>
    </div>
    <figcaption>Dwindle and Grid are planned.</figcaption>
  </figure>
</template>

<style scoped>
figcaption {
  margin-top: 12px;
  text-align: center;
  font-size: 0.9rem;
  color: var(--vp-c-text-2);
}

.demo {
  position: relative;
  margin: 0;
}

.window {
  position: relative;
  z-index: 1;
}

.fan {
  display: block;
  width: 100%;
}

.lead {
  fill: var(--tr-lead);
}

.wedge {
  stroke: var(--tr-lead);
  stroke-width: 7;
  stroke-linejoin: round;
  opacity: 0.42;
  cursor: pointer;
  transition: opacity 0.4s;
}

.wedge:hover {
  opacity: 0.75;
}

.wedge.lit {
  opacity: 1;
}

.wedge-0,
.wedge-4 { fill: var(--tr-rose); }
.wedge-1,
.wedge-5 { fill: var(--tr-lamp); }
.wedge-2 { fill: var(--tr-sky); }
.wedge-3 { fill: var(--tr-sea); }

.hub {
  fill: var(--tr-cream);
  stroke: var(--tr-lead);
  stroke-width: 7;
}

.crossbar {
  position: relative;
  z-index: 1;
  height: 20px;
  margin: -4px -1%;
  border: 6px solid var(--tr-lead);
  border-radius: 10px;
  background: var(--tr-cream);
}

.area {
  position: relative;
  aspect-ratio: 16 / 8.4;
  overflow: hidden;
  border: solid var(--tr-lead);
  border-width: 7px 9px 9px;
  border-radius: 0 0 16px 16px;
  background: var(--tr-lead);
}

.pane {
  position: absolute;
  border: 3px solid var(--tr-lead);
  border-radius: 11px;
  background-image: var(--tr-sheen);
  background-clip: padding-box;
  transition: left 0.6s, top 0.6s, width 0.6s, height 0.6s, opacity 0.3s;
  transition-timing-function: cubic-bezier(0.3, 1.2, 0.4, 1);
}

.pane-0 { background-color: var(--tr-rose); }
.pane-1 { background-color: var(--tr-cobalt); }
.pane-2 { background-color: var(--tr-lamp); }
.pane-3 { background-color: var(--tr-sea); }
.pane-4 { background-color: var(--tr-sky); }

.hidden {
  opacity: 0;
}

.focused {
  z-index: 1;
  box-shadow: inset 0 0 0 3px var(--tr-cream);
}

.light {
  height: 84px;
  margin: 0 8%;
}

.light::before {
  content: '';
  display: block;
  height: 46px;
  background: linear-gradient(
    90deg,
    var(--tr-rose) 8%,
    var(--tr-cobalt) 24% 50%,
    var(--tr-lamp) 66%,
    var(--tr-sea) 80%,
    var(--tr-sky)
  );
  filter: blur(26px);
  opacity: 0.45;
  transform: skewX(-28deg);
}

.choices {
  position: relative;
  z-index: 1;
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 4px;
  margin-top: -44px;
}

.choices button {
  min-height: 36px;
  padding: 0 13px;
  border-radius: 8px;
  color: var(--vp-c-text-1);
  font-size: 14px;
  font-weight: 600;
}

.choices button:hover {
  background: color-mix(in srgb, var(--vp-c-bg) 70%, transparent);
}

.choices button[aria-pressed='true'] {
  color: var(--vp-button-brand-text);
  background: var(--vp-button-brand-bg);
}

@media (prefers-reduced-motion: reduce) {
  .pane,
  .wedge {
    transition: none;
  }
}
</style>
