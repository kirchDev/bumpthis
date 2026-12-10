<script setup lang="ts">
import { parseDate, today } from '@internationalized/date';
import type { DateValue } from 'reka-ui';
import Calendar from './ui/calendar/Calendar.vue';

const date = defineModel<string>({ required: true });
const open = ref(false);
const selected = computed(() => {
  try {
    return date.value ? parseDate(date.value) : undefined;
  } catch {
    return undefined;
  }
});

function chooseDate(value: DateValue | undefined) {
  date.value = value?.toString() ?? '';
  open.value = false;
}
</script>

<template>
  <div class="grid min-w-0 gap-2 text-sm">
    <label id="playground-date-label" for="playground-date" class="font-medium">
      UTC date
    </label>
    <UiPopover v-model:open="open">
      <UiPopoverTrigger as-child>
        <UiButton
          id="playground-date"
          variant="outline"
          class="w-full justify-start gap-2 font-normal"
          aria-labelledby="playground-date-label playground-date-value"
        >
          <Icon name="lucide:calendar-days" class="size-4" aria-hidden="true" />
          <span
            id="playground-date-value"
            class="min-w-0 truncate"
            :class="{ 'text-muted-foreground': !date }"
          >
            {{ date || 'Pick a date' }}
          </span>
        </UiButton>
      </UiPopoverTrigger>
      <UiPopoverContent
        align="start"
        class="w-auto p-0"
        aria-labelledby="playground-date-label"
        @open-auto-focus.prevent
      >
        <Calendar
          label="UTC date"
          :model-value="selected"
          :today="today('UTC')"
          @update:model-value="chooseDate"
        />
      </UiPopoverContent>
    </UiPopover>
  </div>
</template>
