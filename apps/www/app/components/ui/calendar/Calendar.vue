<script setup lang="ts">
// Adapted from the shadcn-vue New York Calendar, with duxt's buttons and icons.
// https://github.com/unovue/shadcn-vue/tree/e2781aef67b4c9dc7c14d0a70a5fccb0255c01de/apps/v4/registry/new-york-v4/ui/calendar
import { buttonVariants } from '@duxt/components/ui/button';
import { cn } from '@duxt/lib/utils';
import {
  CalendarCell,
  CalendarCellTrigger,
  CalendarGrid,
  CalendarGridBody,
  CalendarGridHead,
  CalendarGridRow,
  CalendarHeadCell,
  CalendarHeader,
  CalendarHeading,
  CalendarNext,
  CalendarPrev,
  CalendarRoot,
  type DateValue
} from 'reka-ui';

defineProps<{
  label: string;
  today: DateValue;
}>();
const model = defineModel<DateValue>();
const navigationClass = cn(
  buttonVariants({ variant: 'outline', size: 'icon-sm' }),
  'size-7 bg-transparent p-0'
);
const dayClass = cn(
  buttonVariants({ variant: 'ghost', size: 'icon-sm' }),
  'p-0 font-normal',
  '[&[data-today]:not([data-selected])]:bg-accent [&[data-today]:not([data-selected])]:text-accent-foreground',
  'data-[selected]:bg-primary data-[selected]:text-primary-foreground [&[data-selected]:hover]:bg-primary [&[data-selected]:hover]:text-primary-foreground',
  'data-[disabled]:opacity-50 data-[outside-view]:text-muted-foreground'
);
</script>

<template>
  <CalendarRoot
    v-slot="{ grid, weekDays }"
    v-model="model"
    :calendar-label="label"
    :default-placeholder="today"
    weekday-format="short"
    initial-focus
    fixed-weeks
    data-slot="calendar"
    class="p-3"
  >
    <CalendarHeader class="flex items-center justify-between gap-2">
      <CalendarPrev :class="navigationClass">
        <Icon name="lucide:chevron-left" class="size-4" aria-hidden="true" />
      </CalendarPrev>
      <CalendarHeading class="text-sm font-medium" />
      <CalendarNext :class="navigationClass">
        <Icon name="lucide:chevron-right" class="size-4" aria-hidden="true" />
      </CalendarNext>
    </CalendarHeader>

    <CalendarGrid
      v-for="month in grid"
      :key="month.value.toString()"
      class="mt-4 w-full border-collapse"
    >
      <CalendarGridHead>
        <CalendarGridRow class="flex">
          <CalendarHeadCell
            v-for="day in weekDays"
            :key="day"
            class="w-8 rounded-md text-xs font-normal text-muted-foreground"
          >
            {{ day }}
          </CalendarHeadCell>
        </CalendarGridRow>
      </CalendarGridHead>
      <CalendarGridBody>
        <CalendarGridRow
          v-for="week in month.rows"
          :key="week[0]?.toString()"
          class="mt-2 flex"
        >
          <CalendarCell
            v-for="day in week"
            :key="day.toString()"
            :date="day"
            class="p-0 text-center text-sm focus-within:relative focus-within:z-20"
          >
            <CalendarCellTrigger
              as="button"
              :day="day"
              :month="month.value"
              :aria-current="day.compare(today) === 0 ? 'date' : undefined"
              :data-today="day.compare(today) === 0 ? '' : undefined"
              :class="dayClass"
            />
          </CalendarCell>
        </CalendarGridRow>
      </CalendarGridBody>
    </CalendarGrid>
  </CalendarRoot>
</template>
