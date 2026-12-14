<script setup lang="ts">
import { shareInput } from '../../../../dist/playground/share.js';
import { playgroundExample } from '../../playground-example';
import { loadPlaygroundEngine } from '../utils/load-playground-engine';

const props = defineProps<{ playgroundTo: string }>();
const minimumWait = 300;

interface Preview {
  nextVersion: string | null;
  bump: string;
  commits: { bump: string; rule: string }[];
}

const lastTag = ref(playgroundExample.baseTag);
const messages = ref(
  playgroundExample.commits.map(({ message }) => message).join('\n')
);
const ready = ref(false);
const pending = ref(false);
const errorMessage = ref('');
const result = shallowRef<{
  preview: Preview;
  messages: string[];
  fragment?: string;
}>();
let forecast: Awaited<ReturnType<typeof loadPlaygroundEngine>> | undefined;

onMounted(() => {
  ready.value = true;
});

async function predict() {
  if (pending.value) return;
  const commitMessages = messages.value
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);
  const input = {
    ...playgroundExample,
    baseTag: lastTag.value,
    commits: commitMessages.map((message) => ({ message })),
    targets: []
  };
  const started = performance.now();
  pending.value = true;
  let nextResult: typeof result.value;
  let nextError = '';
  try {
    forecast ??= await loadPlaygroundEngine();
    const preview: Preview = forecast(input);
    const { fragment } = await shareInput(input);
    nextResult = { preview, messages: commitMessages, fragment };
  } catch (error) {
    nextError = error instanceof Error ? error.message : String(error);
  }

  const remaining = minimumWait - (performance.now() - started);
  if (remaining > 0)
    await new Promise<void>((resolve) =>
      setTimeout(resolve, Math.ceil(remaining))
    );
  result.value = nextResult;
  errorMessage.value = nextError;
  pending.value = false;
}
</script>

<template>
  <UiCard class="min-w-0 gap-0 overflow-hidden py-0">
    <div class="flex items-center gap-2.5 border-b bg-muted/40 px-5 py-3.5">
      <Icon
        name="lucide:flask-conical"
        class="size-4 text-primary"
        aria-hidden="true"
      />
      <h3 class="font-semibold">Predict a release</h3>
    </div>
    <form class="grid gap-3.5 p-5" @submit.prevent="predict">
      <div class="grid gap-2">
        <label for="showcase-last-tag" class="text-sm font-medium"
          >Last tag</label
        >
        <UiInput
          id="showcase-last-tag"
          v-model="lastTag"
          placeholder="e.g. v1.3.2"
          autocomplete="off"
          spellcheck="false"
          class="font-mono"
        />
      </div>
      <div class="grid gap-2">
        <label for="showcase-commit-messages" class="text-sm font-medium"
          >Commit messages</label
        >
        <UiTextarea
          id="showcase-commit-messages"
          v-model="messages"
          aria-describedby="showcase-commit-help"
          rows="3"
          spellcheck="false"
          class="min-h-20 resize-y font-mono"
        />
        <p id="showcase-commit-help" class="text-xs text-muted-foreground">
          One commit subject per line, oldest first.
        </p>
      </div>
      <UiButton
        type="submit"
        class="w-full"
        aria-controls="showcase-prediction"
        :aria-busy="pending || undefined"
        :disabled="!ready || pending"
      >
        <Icon
          :name="pending ? 'lucide:loader-circle' : 'lucide:play'"
          class="size-4"
          :class="{ 'motion-safe:animate-spin': pending }"
          aria-hidden="true"
        />
        Predict
      </UiButton>
    </form>

    <div
      id="showcase-prediction"
      class="grid motion-safe:transition-all motion-safe:duration-300 motion-safe:ease-out"
      :class="
        result || errorMessage
          ? 'grid-rows-[1fr] border-t opacity-100'
          : 'grid-rows-[0fr] opacity-0'
      "
      :aria-busy="pending || undefined"
    >
      <div class="overflow-hidden">
        <p
          v-if="errorMessage"
          class="px-5 py-4 text-sm text-destructive"
          role="alert"
        >
          {{ errorMessage }}
        </p>
        <div v-else-if="result" class="grid gap-3 bg-muted/25 px-5 py-4">
          <div
            role="status"
            aria-atomic="true"
            class="flex flex-wrap items-end justify-between gap-2"
          >
            <div>
              <h4 class="text-sm font-medium text-muted-foreground">
                Next version
              </h4>
              <output
                class="block font-mono text-3xl font-semibold wrap-anywhere"
                >{{
                  result.preview.nextVersion ?? 'No release pending'
                }}</output
              >
            </div>
            <UiBadge
              v-if="result.preview.nextVersion"
              variant="outline"
              class="border-primary/40 text-primary"
            >
              {{ result.preview.bump }} bump
            </UiBadge>
          </div>
          <ul
            v-if="result.preview.commits.length"
            aria-label="Commit decisions"
            class="max-h-32 divide-y overflow-y-auto border-y text-sm"
          >
            <li
              v-for="({ bump, rule }, index) in result.preview.commits"
              :key="index"
              class="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 py-2"
            >
              <code class="font-medium wrap-anywhere">{{
                result.messages[index]
              }}</code>
              <span class="text-xs text-muted-foreground"
                >{{ bump }} · {{ rule }}</span
              >
            </li>
          </ul>
          <UiButton
            v-if="result.fragment"
            as-child
            variant="link"
            class="h-auto justify-self-start p-0"
          >
            <NuxtLink :to="props.playgroundTo + result.fragment">
              Open in the playground
              <Icon
                name="lucide:arrow-right"
                class="size-4"
                aria-hidden="true"
              />
            </NuxtLink>
          </UiButton>
          <p v-else class="text-sm text-muted-foreground">
            These inputs are too large for a playground link.
          </p>
        </div>
      </div>
    </div>
  </UiCard>
</template>
