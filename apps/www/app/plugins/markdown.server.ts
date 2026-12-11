export default defineNuxtPlugin(() => {
  const { path } = useRoute();
  // The Copy page menu opens after hydration, so the crawler misses its link.
  if (import.meta.prerender && !path.endsWith('.html')) {
    prerenderRoutes(`${path}.md`);
  }
});
