<script lang="ts">
  import type { CustomColumn } from '../api';
  import { t } from '../i18n';
  import StarInput from './StarInput.svelte';

  /** Поле своего столбца; value — текст поля (у оценки — число звёзд, у «да/нет» — yes/no). */
  let {
    column,
    id,
    value = $bindable(),
    disabled = false,
  }: { column: CustomColumn; id: string; value: string; disabled?: boolean } = $props();
</script>

{#if column.kind === 'rating'}
  <StarInput {id} bind:value={() => Number(value) || 0, (v) => (value = String(v))} />
{:else if column.kind === 'enum'}
  <select {id} class="field" bind:value {disabled}>
    <option value="">—</option>
    {#each column.values as option (option)}
      <option value={option}>{option}</option>
    {/each}
    {#if value && !column.values.includes(value)}
      <option {value}>{value}</option>
    {/if}
  </select>
{:else if column.kind === 'bool'}
  <select {id} class="field narrow" bind:value {disabled}>
    <option value="">—</option>
    <option value="yes">{t.customColumns.yes}</option>
    <option value="no">{t.customColumns.no}</option>
  </select>
{:else if column.kind === 'date'}
  <input {id} type="date" class="field narrow" bind:value {disabled} />
{:else if column.kind === 'comments'}
  <textarea {id} class="field" rows="3" bind:value {disabled}></textarea>
{:else if column.kind === 'int' || column.kind === 'float'}
  <input {id} class="field narrow" inputmode={column.kind === 'int' ? 'numeric' : 'decimal'} bind:value {disabled} />
{:else}
  <input {id} class="field" bind:value spellcheck="false" {disabled} />
{/if}

<style>
  .narrow {
    width: 160px;
    max-width: 100%;
  }
</style>
