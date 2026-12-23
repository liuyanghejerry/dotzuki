<template>
  <div class="flex flex-col h-full">
    <div class="px-4 py-4 border-b border-border">
      <h2 class="text-xs font-semibold uppercase tracking-wider text-ink-faint">{{ $t('data.title') }}</h2>
    </div>
    <nav class="flex-1 overflow-y-auto">
      <button
        v-for="table in tables"
        :key="table.id"
        @click="selectTable(table.id)"
        :class="[
          'w-full flex items-center gap-2 px-4 py-2.5 text-sm transition-colors text-left',
          selectedTableId === table.id
            ? 'bg-accent-selected text-accent-ink-strong border-l-2 border-accent-ink'
            : 'text-ink-muted hover:text-ink-secondary hover:bg-surface-hover border-l-2 border-transparent'
        ]"
      >
        <AppIcon :name="table.icon" :size="15" />
        <span class="truncate">{{ localize(table.label) }}</span>
      </button>

      <div class="my-1.5 border-t border-border-subtle" />

      <!-- Declarative Battle Rules (`rules.ron`) visual + RON code studio -->
      <button
        data-testid="open-battle-rules"
        @click="selectRulesView()"
        :class="[
          'w-full flex items-center gap-2 px-4 py-2.5 text-sm transition-colors text-left',
          isRulesView
            ? 'bg-accent-selected text-accent-ink-strong border-l-2 border-accent-ink font-medium'
            : 'text-ink-muted hover:text-ink-secondary hover:bg-surface-hover border-l-2 border-transparent'
        ]"
      >
        <span class="text-sm leading-none">⚔</span>
        <span class="truncate">{{ $t('data.battleRules') }}</span>
      </button>
    </nav>
    <div v-if="!tables.length && !isRulesView" class="flex-1 flex items-center justify-center p-4">
      <p class="text-xs text-ink-disabled text-center">
        {{ $t('data.noTables') }}<br />{{ $t('data.noTablesHint') }}
      </p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { useDataActivity } from '@/composables/useDataActivity'
import { useLocalize } from '@/composables/useLocalize'
import AppIcon from '@/components/AppIcon.vue'

const { localize } = useLocalize()
const { selectedTableId, tables, isRulesView, selectTable, selectRulesView } = useDataActivity()
</script>
