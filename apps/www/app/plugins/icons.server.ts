// Icons rendered after hydration use the full client bundle.
export default defineNuxtPlugin(({ hook, payload }) => {
  hook('app:rendered', () => {
    for (const key of Object.keys(payload.data)) {
      if (key.startsWith('i-')) delete payload.data[key];
    }
  });
});
