<script setup lang="ts" generic="Value extends string">
const props = defineProps<{
  id: string;
  label: string;
  options: readonly { value: Value; label: string; example: string }[];
}>();
const model = defineModel<Value>({ required: true });
const label = computed(
  () =>
    props.options.find(({ value }) => value === model.value)?.label ??
    model.value
);

function select(value: unknown) {
  const option = props.options.find((option) => option.value === value);
  if (option) model.value = option.value;
}
</script>

<template>
  <div class="grid min-w-0 gap-2 text-sm">
    <label :for="id" class="font-medium">{{ props.label }}</label>
    <UiSelect :model-value="model" @update:model-value="select">
      <UiSelectTrigger
        :id="id"
        class="bg-background font-mono font-medium hover:bg-accent dark:bg-input/30 dark:hover:bg-input/50"
      >
        <UiSelectValue>{{ label }}</UiSelectValue>
      </UiSelectTrigger>
      <UiSelectContent
        align="start"
        class="w-[var(--reka-select-trigger-width)] sm:min-w-72"
      >
        <UiSelectItem
          v-for="option in options"
          :key="option.value"
          :value="option.value"
          :text-value="option.label"
          class="ps-8 pe-2 [&>span:first-child]:start-2 [&>span:first-child]:end-auto [&>span:last-child]:w-full"
        >
          <span class="flex items-center gap-3 text-xs">
            <span class="font-mono">{{ option.label }}</span>
            {{ ' ' }}
            <span
              :title="option.example"
              class="ms-auto truncate text-muted-foreground"
            >
              {{ option.example }}
            </span>
          </span>
        </UiSelectItem>
      </UiSelectContent>
    </UiSelect>
  </div>
</template>
