<script setup lang="ts">
import BaseLandingShowcase from '@duxt/components/DuxtLandingShowcase.vue';

const props = defineProps<{
  showcase: DuxtResolved<DuxtShowcase>;
  index: number;
}>();

const headingId = computed(() => `duxt-showcase-${props.index}`);
const demo = computed(() => props.showcase.demo);
const reversed = computed(
  () => props.showcase.reverse ?? props.index % 2 === 1
);
</script>

<template>
  <section
    v-if="demo.type === 'frame' && demo.to === '/playground/embed'"
    :aria-labelledby="headingId"
    class="mx-auto max-w-(--duxt-container-width) px-4 py-12 sm:py-16 lg:px-8"
  >
    <!-- Keep both columns anchored while the response opens below the form. -->
    <div class="grid items-start gap-8 lg:grid-cols-2 lg:gap-16">
      <DuxtLandingProse
        :prose="showcase"
        :heading-id="headingId"
        :class="{ 'lg:order-2': reversed }"
      />
      <PlaygroundPrediction
        :playground-to="showcase.action?.to ?? '/playground'"
      />
    </div>
  </section>
  <BaseLandingShowcase v-else :showcase="showcase" :index="index" />
</template>
