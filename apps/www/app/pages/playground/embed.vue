<script setup lang="ts">
definePageMeta({ layout: false });

const colorMode = useColorMode();

function syncColorMode({ key, newValue }: StorageEvent) {
  if (
    key === 'nuxt-color-mode' &&
    (newValue === 'light' || newValue === 'dark' || newValue === 'system')
  ) {
    colorMode.preference = newValue;
  }
}

onMounted(() => window.addEventListener('storage', syncColorMode));
onBeforeUnmount(() => window.removeEventListener('storage', syncColorMode));
</script>

<template>
  <div class="flex min-h-dvh flex-col bg-muted/25 text-foreground">
    <main id="duxt-main" class="flex-1">
      <PlaygroundTool />
    </main>
    <UiToaster position="bottom-right" />
  </div>
</template>
