<script setup lang="ts">
import {
  maxCommits,
  readFragment,
  readImport,
  shareInput,
  visibleVersionFields
} from '../../../../dist/playground/share.js';
import { playgroundExample as example } from '../../playground-example';

interface Input {
  version: 1;
  baseTag: string;
  breakingAsMinor: boolean;
  featureAsPatch: boolean;
  versionScheme: 'semver' | 'calver';
  prerelease: string;
  date: string;
  targetId: string;
  versionTags: string;
  candidateChanged: boolean;
  commits: { message: string; id?: string }[];
}

interface Preview {
  nextVersion: string | null;
  bump: string;
  commits: { bump: string; rule: string }[];
  markdown: string;
}

type ReleaseType = 'stable' | 'candidate' | 'nightly' | 'snapshot';

declare const __PLAYGROUND_STARTING_PREVIEW__: Preview;

useSeoMeta({
  title: 'Release playground',
  description: 'Try bumpthis release predictions and share runnable examples.'
});

const input = ref<Input>(structuredClone(example));
const startingInput = JSON.stringify(example);
const route = useRoute();
const forecast = shallowRef<(input: Input) => Preview>();
const loadError = ref('');
const linkError = ref('');
const readingLink = ref(false);
const versionFields = computed(() => visibleVersionFields(input.value));
const releaseType = computed<ReleaseType>({
  get() {
    const channel = input.value.prerelease.trim();
    if (!channel) return 'stable';
    return channel === 'nightly' || channel === 'snapshot'
      ? channel
      : 'candidate';
  },
  set(type) {
    input.value.prerelease =
      type === 'stable' ? '' : type === 'candidate' ? 'rc' : type;
  }
});
const schemeOptions = [
  { value: 'semver', label: 'SemVer', example: '1.4.0' },
  { value: 'calver', label: 'CalVer', example: '2026.3.10' }
] as const;
const versionExample = computed(() =>
  input.value.versionScheme === 'calver' ? '2026.3.10' : '1.4.0'
);
const releaseOptions = computed(() => {
  const base = versionExample.value;
  const channel =
    releaseType.value === 'candidate' ? input.value.prerelease.trim() : 'rc';
  return [
    { value: 'stable', label: 'Stable', example: base },
    { value: 'candidate', label: 'Candidate', example: `${base}-${channel}.1` },
    {
      value: 'nightly',
      label: 'Nightly',
      example: `${base}-nightly.20260308.1`
    },
    {
      value: 'snapshot',
      label: 'Snapshot',
      example: `${base}-snapshot.g0123456789abcdef0123456789abcdef01234567`
    }
  ] as const;
});
const candidateOptions = computed(() =>
  ['rc', 'beta', 'alpha'].map((value) => ({
    value,
    label: value,
    example: `${versionExample.value}-${value}.1`
  }))
);

const transferOpen = ref(false);
const payload = useTemplateRef<{ $el: HTMLTextAreaElement }>('payload');
let transferTrigger: HTMLElement | null = null;
const importing = ref(false);
const transferLabel = ref('');
const transferText = ref('');
const transferStatus = ref('');
const gitLogCommand =
  'git --no-pager log --no-color --format=medium <tag>..HEAD';

const current = computed<Input>(() => {
  const {
    baseTag,
    breakingAsMinor,
    featureAsPatch,
    versionScheme,
    prerelease,
    date,
    targetId,
    versionTags,
    candidateChanged,
    commits
  } = input.value;
  return {
    version: 1,
    baseTag,
    breakingAsMinor,
    featureAsPatch,
    versionScheme,
    prerelease,
    date,
    targetId,
    versionTags,
    candidateChanged,
    commits: commits.map(({ message, id }) =>
      id ? { message, id } : { message }
    )
  };
});

const release = computed<{ preview?: Preview; error?: string; pending?: true }>(
  () => {
    if (linkError.value || loadError.value)
      return { error: linkError.value || loadError.value };
    if (readingLink.value) return { pending: true };
    if (!forecast.value)
      return JSON.stringify(current.value) === startingInput
        ? { preview: __PLAYGROUND_STARTING_PREVIEW__ }
        : { pending: true };
    try {
      return { preview: forecast.value(current.value) };
    } catch (error) {
      return { error: String(error) };
    }
  }
);

function restoreInput(restored: Partial<Input>) {
  input.value = {
    ...example,
    ...restored,
    prerelease: restored.prerelease?.trim() ?? ''
  };
}

onMounted(async () => {
  watch(
    () => route.hash,
    async (_hash, _previous, onCleanup) => {
      let active = true;
      onCleanup(() => {
        active = false;
      });
      transferOpen.value = false;
      linkError.value = '';
      // Nuxt restores the fragment after hydration. The full path preserves its encoding.
      const fragment = route.fullPath.indexOf('#');
      readingLink.value = fragment !== -1;
      try {
        const restored =
          fragment !== -1
            ? await readFragment(route.fullPath.slice(fragment))
            : structuredClone(example);
        if (active) restoreInput(restored);
      } catch (error) {
        if (active) {
          input.value = { ...example, baseTag: '', commits: [] };
          linkError.value = String(error);
        }
      } finally {
        if (active) readingLink.value = false;
      }
    },
    { immediate: true }
  );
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

async function openTransfer(importInput: boolean, event: MouseEvent) {
  transferTrigger = event.currentTarget as HTMLElement;
  importing.value = importInput;
  transferStatus.value = '';
  if (importInput) {
    transferLabel.value = 'Paste a Git log, playground link or JSON';
    transferText.value = '';
  } else {
    const shared = await shareInput(current.value);
    if (shared.fragment !== undefined) {
      const url = new URL(location.href);
      url.hash = shared.fragment;
      transferLabel.value = 'Link to this example';
      transferText.value = url.href;
    } else {
      transferLabel.value =
        'This example exceeds the 8,000-character compressed fragment limit. Copy the JSON to import it elsewhere.';
      transferText.value = shared.text;
    }
  }
  transferOpen.value = true;
}

function focusPayload(event: Event) {
  const field = payload.value?.$el;
  if (!field) return;
  event.preventDefault();
  field.focus();
  if (!importing.value) field.select();
}

function restoreTransferFocus(event: Event) {
  if (!transferTrigger?.isConnected) return;
  event.preventDefault();
  transferTrigger.focus();
}

async function submitTransfer() {
  if (importing.value) {
    try {
      const restored = await readImport(transferText.value, current.value);
      restoreInput(restored);
      linkError.value = '';
      transferOpen.value = false;
    } catch (error) {
      transferStatus.value = String(error);
    }
  } else {
    try {
      payload.value?.$el.select();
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
        <UiButton variant="outline" @click="openTransfer(true, $event)">
          Import input
        </UiButton>
        <UiButton @click="openTransfer(false, $event)">Share example</UiButton>
      </div>
    </div>

    <div class="grid items-start gap-4 md:grid-cols-2">
      <UiCard
        role="region"
        aria-labelledby="input-title"
        class="min-w-0 gap-4 p-4 sm:p-6"
        @input="linkError = ''"
      >
        <h2 id="input-title" class="text-xl font-semibold">Release input</h2>
        <div class="grid gap-2 text-sm">
          <label for="playground-base-tag" class="font-medium">Last tag</label>
          <UiInput
            id="playground-base-tag"
            v-model="input.baseTag"
            class="font-mono"
            placeholder="No previous release"
            spellcheck="false"
          />
        </div>
        <PlaygroundSelect
          id="playground-scheme"
          v-model="input.versionScheme"
          label="Scheme"
          :options="schemeOptions"
          @update:model-value="linkError = ''"
        />
        <div v-if="input.versionScheme === 'calver'" class="grid gap-2 text-sm">
          <label for="playground-date" class="font-medium">UTC date</label>
          <UiInput id="playground-date" v-model="input.date" type="date" />
        </div>
        <PlaygroundSelect
          id="playground-release-type"
          v-model="releaseType"
          label="Release type"
          :options="releaseOptions"
          @update:model-value="linkError = ''"
        />
        <PlaygroundSelect
          v-if="releaseType === 'candidate'"
          id="playground-candidate-channel"
          v-model="input.prerelease"
          label="Candidate channel"
          :options="candidateOptions"
          @update:model-value="linkError = ''"
        />
        <div
          v-if="versionFields.date && input.versionScheme === 'semver'"
          class="grid gap-2 text-sm"
        >
          <label for="playground-date" class="font-medium">UTC date</label>
          <UiInput id="playground-date" v-model="input.date" type="date" />
        </div>
        <div v-if="versionFields.targetId" class="grid gap-2 text-sm">
          <label for="playground-target" class="font-medium"
            >Target commit ID</label
          >
          <UiInput
            id="playground-target"
            v-model="input.targetId"
            class="font-mono"
            placeholder="Uses last commit ID by default"
            spellcheck="false"
          />
        </div>
        <div v-if="versionFields.versionTags" class="grid gap-2 text-sm">
          <label for="playground-tags" class="font-medium"
            >Reachable version tags</label
          >
          <UiTextarea
            id="playground-tags"
            v-model="input.versionTags"
            aria-describedby="playground-tags-help"
            class="font-mono"
            rows="3"
            spellcheck="false"
          />
          <p id="playground-tags-help" class="text-muted-foreground">
            Enter one version per line. Add its full commit ID after a space to
            reuse a prerelease at that commit.
          </p>
        </div>
        <div
          v-if="versionFields.candidateChanged"
          class="flex items-center justify-between gap-2 text-sm"
        >
          <label for="playground-candidate-changed">
            Candidate inputs changed since the previous tag
          </label>
          <UiSwitch
            id="playground-candidate-changed"
            v-model="input.candidateChanged"
            @update:model-value="linkError = ''"
          />
        </div>
        <fieldset class="grid gap-2 rounded-md border border-border px-3 py-2">
          <legend class="px-1 text-sm font-medium">Before 1.0</legend>
          <div class="flex items-center justify-between gap-2 text-sm">
            <label for="playground-breaking">Breaking changes bump minor</label>
            <UiSwitch
              id="playground-breaking"
              v-model="input.breakingAsMinor"
              @update:model-value="linkError = ''"
            />
          </div>
          <div class="flex items-center justify-between gap-2 text-sm">
            <label for="playground-features">Features bump patch</label>
            <UiSwitch
              id="playground-features"
              v-model="input.featureAsPatch"
              @update:model-value="linkError = ''"
            />
          </div>
        </fieldset>
        <div>
          <h3 class="font-medium">Commits</h3>
          <p class="mt-1 text-sm text-muted-foreground">
            Oldest first. Give a commit a hexadecimal ID to reference it in a
            revert.
          </p>
        </div>
        <UiCard
          v-for="(commit, index) in input.commits"
          :key="index"
          class="gap-2 rounded-md bg-muted/30 p-3 shadow-none"
        >
          <div class="flex items-end justify-between gap-2">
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
          <div class="grid gap-2 text-sm">
            <label :for="`commit-id-${index + 1}`" class="font-medium">
              ID
              <span class="font-normal text-muted-foreground">(optional)</span>
            </label>
            <UiInput
              :id="`commit-id-${index + 1}`"
              v-model="commit.id"
              class="font-mono"
              placeholder="e.g. abc1234"
              spellcheck="false"
            />
          </div>
        </UiCard>
        <UiButton
          id="add-commit"
          variant="outline"
          class="self-start"
          :disabled="input.commits.length >= maxCommits"
          @click="addCommit"
        >
          Add commit
        </UiButton>
        <p
          v-if="input.commits.length >= maxCommits"
          class="text-sm text-muted-foreground"
        >
          This input has reached the {{ maxCommits }}-commit limit. Use a
          narrower range (<code>&lt;tag&gt;..HEAD</code>).
        </p>
      </UiCard>

      <UiCard
        role="region"
        aria-labelledby="output-title"
        tabindex="0"
        class="h-[36rem] min-w-0 gap-4 overflow-y-auto p-4 sm:p-6 [&>*]:shrink-0"
      >
        <h2 id="output-title" class="text-xl font-semibold">Release preview</h2>
        <p
          v-if="release.pending"
          role="status"
          class="text-sm text-muted-foreground"
        >
          Calculating release preview…
        </p>
        <template v-else>
          <UiCard class="gap-1 rounded-lg bg-muted/50 p-4 shadow-none">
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
                    : '—'
              }}
            </output>
            <p
              v-if="release.preview?.nextVersion"
              class="mt-1 text-sm text-primary"
            >
              {{ release.preview.bump }} bump
            </p>
          </UiCard>
          <UiAlert v-if="release.error" variant="destructive">
            <UiAlertDescription>{{ release.error }}</UiAlertDescription>
          </UiAlert>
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
        </template>
      </UiCard>
    </div>

    <UiDialog v-model:open="transferOpen">
      <UiDialogContent
        :show-close-button="false"
        class="max-h-[calc(100dvh-2rem)] overflow-y-auto"
        @open-auto-focus="focusPayload"
        @close-auto-focus="restoreTransferFocus"
      >
        <UiDialogHeader>
          <UiDialogTitle>{{
            importing ? 'Import input' : 'Share example'
          }}</UiDialogTitle>
        </UiDialogHeader>
        <div class="grid gap-2">
          <UiDialogDescription
            as="label"
            for="transfer-payload"
            class="font-medium text-foreground"
          >
            {{ transferLabel }}
          </UiDialogDescription>
          <UiTextarea
            id="transfer-payload"
            ref="payload"
            v-model="transferText"
            :readonly="!importing"
            :aria-describedby="importing ? 'playground-import-help' : undefined"
            rows="6"
            spellcheck="false"
            class="resize-y font-mono"
          />
          <p
            v-if="importing"
            id="playground-import-help"
            class="text-sm text-muted-foreground"
          >
            For Git logs, set the last tag above and paste plain
            <code>git log</code> output or use
            <code class="wrap-anywhere">{{ gitLogCommand }}</code>.
          </p>
          <p v-if="transferStatus" role="status" class="text-sm">
            {{ transferStatus }}
          </p>
        </div>
        <UiDialogFooter>
          <UiDialogClose as-child>
            <UiButton variant="outline">Close</UiButton>
          </UiDialogClose>
          <UiButton @click="submitTransfer">{{
            importing ? 'Load input' : 'Copy'
          }}</UiButton>
        </UiDialogFooter>
      </UiDialogContent>
    </UiDialog>
    <noscript
      >Enable JavaScript to edit the example or open a shared preview.</noscript
    >
  </div>
</template>
