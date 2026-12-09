<script setup lang="ts">
import {
  readFragment,
  readInput,
  shareInput
} from '../../../../dist/playground/share.js';

interface Input {
  version: 1;
  baseTag: string;
  breakingAsMinor: boolean;
  featureAsPatch: boolean;
  commits: { message: string; id?: string }[];
}

interface Preview {
  nextVersion: string | null;
  bump: string;
  commits: { bump: string; rule: string }[];
  markdown: string;
}

useSeoMeta({
  title: 'Release playground',
  description: 'Try bumpthis release predictions and share runnable examples.'
});

const example: Input = {
  version: 1,
  baseTag: 'v0.3.2',
  breakingAsMinor: true,
  featureAsPatch: false,
  commits: [
    { message: 'feat(cli): export release notes', id: 'abc1234' },
    { message: 'fix: preserve line breaks' }
  ]
};
const input = ref<Input>(structuredClone(example));
const route = useRoute();
const forecast = shallowRef<(input: Input) => Preview>();
const loadError = ref('');
const linkError = ref('');

const transfer = useTemplateRef<HTMLDialogElement>('transfer');
const payload = useTemplateRef<HTMLTextAreaElement>('payload');
const importing = ref(false);
const transferLabel = ref('');
const transferText = ref('');
const transferStatus = ref('');

const current = computed<Input>(() => {
  const { baseTag, breakingAsMinor, featureAsPatch, commits } = input.value;
  return {
    version: 1,
    baseTag,
    breakingAsMinor,
    featureAsPatch,
    commits: commits.map(({ message, id }) =>
      id ? { message, id } : { message }
    )
  };
});

const release = computed<{ preview?: Preview; error?: string }>(() => {
  if (linkError.value || loadError.value)
    return { error: linkError.value || loadError.value };
  if (!forecast.value) return {};
  try {
    return { preview: forecast.value(current.value) };
  } catch (error) {
    return { error: String(error) };
  }
});

function loadLink() {
  transfer.value?.close();
  linkError.value = '';
  // Nuxt restores the fragment after hydration. The full path preserves its encoding.
  const fragment = route.fullPath.indexOf('#');
  try {
    input.value =
      fragment !== -1
        ? readFragment(route.fullPath.slice(fragment))
        : structuredClone(example);
  } catch (error) {
    input.value = { ...example, baseTag: '', commits: [] };
    linkError.value = String(error);
  }
}

onMounted(async () => {
  watch(() => route.hash, loadLink, { immediate: true });
  try {
    const assets = '/playground-assets';
    const adapterUrl = `${assets}/predict.js`;
    const [response, { predict }] = await Promise.all([
      fetch(`${assets}/bumpthis.wasm`),
      import(/* @vite-ignore */ adapterUrl) as Promise<
        typeof import('../../../../dist/playground/predict.js')
      >
    ]);
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const engine = await WebAssembly.compile(await response.arrayBuffer());
    forecast.value = (input) => predict(engine, input);
  } catch (error) {
    loadError.value = `Could not load the WebAssembly release engine. ${error}`;
  }
});

async function addCommit() {
  input.value.commits.push({ message: '' });
  linkError.value = '';
  await nextTick();
  document
    .getElementById(`commit-message-${input.value.commits.length}`)
    ?.focus();
}

function removeCommit(index: number) {
  input.value.commits.splice(index, 1);
  linkError.value = '';
  document.getElementById('add-commit')?.focus();
}

async function openTransfer(importInput: boolean) {
  importing.value = importInput;
  transferStatus.value = '';
  if (importInput) {
    transferLabel.value = 'Paste a versioned playground input';
    transferText.value = '';
  } else {
    const shared = shareInput(current.value);
    if (shared.fragment !== undefined) {
      const url = new URL(location.href);
      url.hash = shared.fragment;
      transferLabel.value = 'Link to this example';
      transferText.value = url.href;
    } else {
      transferLabel.value =
        'This example exceeds the 8,000-character fragment limit. Copy the input to import it elsewhere.';
      transferText.value = shared.text;
    }
  }
  await nextTick();
  transfer.value?.showModal();
  payload.value?.focus();
  if (!importInput) payload.value?.select();
}

async function submitTransfer() {
  if (importing.value) {
    try {
      input.value = readInput(transferText.value);
      linkError.value = '';
      transfer.value?.close();
    } catch (error) {
      transferStatus.value = String(error);
    }
  } else {
    try {
      payload.value?.select();
      await navigator.clipboard.writeText(transferText.value);
      transferStatus.value = 'Copied.';
    } catch {
      transferStatus.value = 'Select the text and copy it manually.';
    }
  }
}
</script>

<template>
  <div class="mx-auto max-w-6xl px-4 py-8 sm:px-6 sm:py-12">
    <div class="mb-6 flex flex-wrap items-center justify-between gap-4">
      <h1 class="text-3xl font-semibold tracking-tight sm:text-4xl">
        Release playground
      </h1>
      <div class="flex flex-wrap gap-2">
        <UiButton variant="outline" @click="openTransfer(true)">
          Import input
        </UiButton>
        <UiButton @click="openTransfer(false)">Share example</UiButton>
      </div>
    </div>

    <div class="grid items-start gap-4 md:grid-cols-2">
      <section
        aria-labelledby="input-title"
        class="min-w-0 space-y-4 rounded-xl border border-border bg-card p-4 sm:p-6"
        @input="linkError = ''"
      >
        <h2 id="input-title" class="text-xl font-semibold">Release input</h2>
        <label class="block space-y-1.5 text-sm font-medium">
          <span>Last tag</span>
          <UiInput
            v-model="input.baseTag"
            class="font-mono"
            placeholder="No previous release"
            spellcheck="false"
          />
        </label>
        <fieldset class="space-y-2 rounded-md border border-border px-3 py-2">
          <legend class="px-1 text-sm font-medium">Before 1.0</legend>
          <label class="flex items-center gap-2 text-sm">
            <input
              v-model="input.breakingAsMinor"
              type="checkbox"
              class="accent-primary"
            />
            Breaking changes bump minor
          </label>
          <label class="flex items-center gap-2 text-sm">
            <input
              v-model="input.featureAsPatch"
              type="checkbox"
              class="accent-primary"
            />
            Features bump patch
          </label>
        </fieldset>
        <div>
          <h3 class="font-medium">Commits</h3>
          <p class="mt-1 text-sm text-muted-foreground">
            Oldest first. Give a commit a hexadecimal ID to reference it in a
            revert.
          </p>
        </div>
        <div
          v-for="(commit, index) in input.commits"
          :key="index"
          class="space-y-2 rounded-md border border-border bg-muted/30 p-3"
        >
          <div class="flex items-center justify-between gap-2">
            <label
              :for="`commit-message-${index + 1}`"
              class="text-sm font-medium"
            >
              Commit {{ index + 1 }}
            </label>
            <UiButton variant="ghost" size="sm" @click="removeCommit(index)">
              Remove
            </UiButton>
          </div>
          <UiTextarea
            :id="`commit-message-${index + 1}`"
            v-model="commit.message"
            class="resize-y font-mono"
            rows="3"
            spellcheck="false"
          />
          <label class="flex items-center justify-between gap-2 text-sm">
            <span
              >ID <span class="text-muted-foreground">(optional)</span></span
            >
            <UiInput
              v-model="commit.id"
              class="w-1/2 font-mono"
              placeholder="e.g. abc1234"
              spellcheck="false"
            />
          </label>
        </div>
        <UiButton id="add-commit" variant="outline" @click="addCommit">
          Add commit
        </UiButton>
      </section>

      <section
        aria-labelledby="output-title"
        class="min-w-0 space-y-4 rounded-xl border border-border bg-card p-4 sm:p-6"
      >
        <h2 id="output-title" class="text-xl font-semibold">Release preview</h2>
        <div class="rounded-lg border border-border bg-muted/50 p-4">
          <h3 class="text-sm font-medium">Next version</h3>
          <output
            class="mt-1 block font-mono text-2xl font-semibold wrap-anywhere sm:text-3xl"
            aria-live="polite"
          >
            {{
              release.error
                ? '—'
                : release.preview
                  ? (release.preview.nextVersion ?? 'No release pending')
                  : 'Loading…'
            }}
          </output>
          <p
            v-if="release.preview?.nextVersion"
            class="mt-1 text-sm text-primary"
          >
            {{ release.preview.bump }} bump
          </p>
        </div>
        <p v-if="release.error" role="alert" class="text-sm text-destructive">
          {{ release.error }}
        </p>
        <div>
          <h3 class="font-medium">Commit decisions</h3>
          <ol id="decisions" class="list-decimal ps-5 text-sm wrap-anywhere">
            <li
              v-for="({ bump, rule }, index) in release.preview?.commits"
              :key="index"
              class="border-b border-border py-2"
            >
              <strong>{{
                input.commits[index]?.message.split('\n')[0] ||
                '(empty message)'
              }}</strong>
              <div class="text-muted-foreground">{{ bump }} · {{ rule }}</div>
            </li>
          </ol>
        </div>
        <div>
          <h3 class="font-medium">Release notes</h3>
          <pre
            id="notes"
            class="mt-2 rounded-md bg-muted p-3 text-sm whitespace-pre-wrap wrap-anywhere"
            >{{ release.preview?.markdown }}</pre>
        </div>
      </section>
    </div>

    <dialog
      ref="transfer"
      aria-labelledby="transfer-title"
      class="m-auto w-[min(34rem,calc(100%-2rem))] space-y-3 rounded-xl border border-border bg-card p-5 text-card-foreground backdrop:bg-black/50"
    >
      <h2 id="transfer-title" class="text-lg font-semibold">
        {{ importing ? 'Import input' : 'Share example' }}
      </h2>
      <label for="transfer-payload" class="block text-sm">{{
        transferLabel
      }}</label>
      <textarea
        id="transfer-payload"
        ref="payload"
        v-model="transferText"
        :readonly="!importing"
        rows="6"
        spellcheck="false"
        class="w-full resize-y rounded-md border border-input bg-background p-3 font-mono text-sm focus-visible:outline-ring"
      ></textarea>
      <p v-if="transferStatus" role="status" class="text-sm">
        {{ transferStatus }}
      </p>
      <div class="flex flex-wrap justify-end gap-2">
        <UiButton variant="outline" @click="transfer?.close()">Close</UiButton>
        <UiButton @click="submitTransfer">{{
          importing ? 'Load input' : 'Copy'
        }}</UiButton>
      </div>
    </dialog>
    <noscript
      >Enable JavaScript to run the WebAssembly release preview.</noscript
    >
  </div>
</template>
