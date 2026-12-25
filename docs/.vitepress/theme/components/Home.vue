<script setup lang="ts">
import { VPButton } from 'vitepress/theme'
import LayoutDemo from './LayoutDemo.vue'

type Shape = { x: number; y: number; w: number; h: number; tone: string }

const ideas: { title: string; text: string; drawing: Shape[] }[] = [
  {
    title: 'Pick a layout for each workspace',
    text: 'Scroll through your terminals, tile your editor and let everything else float. More layouts are on their way.',
    drawing: [
      { x: 0, y: 0, w: 34, h: 72, tone: 'cobalt' },
      { x: 38, y: 0, w: 34, h: 34, tone: 'lamp' },
      { x: 38, y: 38, w: 34, h: 34, tone: 'sea' },
      { x: 92, y: 0, w: 21, h: 72, tone: 'rose' },
      { x: 117, y: 0, w: 30, h: 72, tone: 'cobalt' },
      { x: 151, y: 0, w: 13, h: 72, tone: 'sky' },
      { x: 184, y: 0, w: 34, h: 34, tone: 'sea' },
      { x: 222, y: 0, w: 34, h: 34, tone: 'sky' },
      { x: 184, y: 38, w: 34, h: 34, tone: 'lamp' },
      { x: 222, y: 38, w: 34, h: 34, tone: 'cobalt' },
    ],
  },
  {
    title: 'Mistakes get a line number',
    text: 'The whole configuration is checked before any of it applies. A typing mistake leaves your session as it was and tells you where to look.',
    drawing: [
      { x: 0, y: 2, w: 10, h: 8, tone: 'quiet' },
      { x: 20, y: 2, w: 96, h: 8, tone: 'quiet' },
      { x: 0, y: 22, w: 10, h: 8, tone: 'quiet' },
      { x: 20, y: 22, w: 150, h: 8, tone: 'quiet' },
      { x: 0, y: 42, w: 10, h: 8, tone: 'rose' },
      { x: 20, y: 42, w: 62, h: 8, tone: 'quiet' },
      { x: 88, y: 42, w: 52, h: 8, tone: 'rose' },
      { x: 0, y: 62, w: 10, h: 8, tone: 'quiet' },
      { x: 20, y: 62, w: 118, h: 8, tone: 'quiet' },
    ],
  },
  {
    title: 'A broken panel is only a broken panel',
    text: 'The bar, launcher and notifications run outside the compositor. If one of them crashes, your windows stay open.',
    drawing: [
      { x: 0, y: 0, w: 128, h: 12, tone: 'broken' },
      { x: 0, y: 17, w: 62, h: 55, tone: 'cobalt' },
      { x: 66, y: 17, w: 62, h: 25.5, tone: 'lamp' },
      { x: 66, y: 46.5, w: 62, h: 25.5, tone: 'sea' },
    ],
  },
  {
    title: 'Still when nothing moves',
    text: 'Only the parts of the screen that changed are drawn again, and an idle desktop draws nothing.',
    drawing: [
      { x: 0, y: 0, w: 62, h: 72, tone: 'quiet' },
      { x: 66, y: 0, w: 62, h: 34, tone: 'quiet' },
      { x: 66, y: 38, w: 29, h: 34, tone: 'quiet' },
      { x: 99, y: 38, w: 29, h: 34, tone: 'lamp' },
    ],
  },
]
</script>

<template>
  <div class="home">
    <section class="hero">
      <div class="intro">
        <h1>Every window in&nbsp;its&nbsp;place</h1>
        <p class="lead">
          Your desktop as stained glass: Transom is a Wayland compositor with a different layout for every workspace, and a typed config that's checked before it touches your session.
        </p>
        <p class="status">It is a preview without a release, and you build it from its source.</p>
        <div class="ways">
          <VPButton text="Install" href="/guide/install" />
          <VPButton theme="alt" text="What Transom is" href="/guide/introduction" />
        </div>
      </div>
      <LayoutDemo />
    </section>
    <section class="ideas" aria-labelledby="ideas">
      <h2 id="ideas">What is different</h2>
      <dl>
        <div v-for="idea in ideas" :key="idea.title">
          <dt>
            <svg viewBox="-2 -2 260 76" aria-hidden="true">
              <rect
                v-for="(shape, index) in idea.drawing"
                :key="index"
                :class="shape.tone"
                :x="shape.x"
                :y="shape.y"
                :width="shape.w"
                :height="shape.h"
                rx="4"
              />
            </svg>
            {{ idea.title }}
          </dt>
          <dd>{{ idea.text }}</dd>
        </div>
      </dl>
    </section>
  </div>
</template>

<style scoped>
.home {
  max-width: 1240px;
  margin: 0 auto;
  padding: 64px 24px 96px;
  overflow-x: clip;
}

.hero {
  display: grid;
  gap: 56px;
  align-items: center;
}

h1 {
  font-size: clamp(2.6rem, 5.4vw, 4.4rem);
  font-stretch: 118%;
  font-weight: 850;
  line-height: 1.02;
  letter-spacing: -0.035em;
  text-wrap: balance;
}

.lead {
  max-width: 36ch;
  margin-top: 24px;
  font-size: 1.2rem;
  line-height: 1.55;
}

.status {
  margin: 14px 0 28px;
  color: var(--vp-c-text-2);
}

.ways {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
}

.ideas {
  margin-top: 96px;
}

h2 {
  font-size: clamp(1.7rem, 3.4vw, 2.3rem);
  font-stretch: 115%;
  font-weight: 800;
  line-height: 1.15;
  letter-spacing: -0.025em;
}

dl {
  display: grid;
  gap: 1px;
  margin: 28px 0 0;
  overflow: hidden;
  border: 1px solid var(--vp-c-divider);
  border-radius: 16px;
  background: var(--vp-c-divider);
}

dl > div {
  padding: 32px;
  background: var(--vp-c-bg-elv);
}

svg {
  display: block;
  width: 260px;
  max-width: 100%;
  margin-bottom: 28px;
}

.rose { fill: var(--tr-rose); }
.lamp { fill: var(--tr-lamp); }
.sky { fill: var(--tr-sky); }
.cobalt { fill: var(--tr-cobalt); }
.sea { fill: var(--tr-sea); }
.quiet { fill: var(--vp-c-border); }

.broken {
  fill: none;
  stroke: var(--tr-rose);
  stroke-width: 1.5;
  stroke-dasharray: 5 4;
}

dt {
  font-size: 1.25rem;
  font-stretch: 110%;
  font-weight: 700;
  line-height: 1.3;
  letter-spacing: -0.01em;
}

dd {
  max-width: 52ch;
  margin: 8px 0 0;
  color: var(--vp-c-text-2);
  line-height: 1.6;
  text-wrap: pretty;
}

@media (min-width: 760px) {
  dl {
    grid-template-columns: 1fr 1fr;
  }
}

@media (min-width: 960px) {
  .hero {
    grid-template-columns: 10fr 13fr;
  }
}
</style>
