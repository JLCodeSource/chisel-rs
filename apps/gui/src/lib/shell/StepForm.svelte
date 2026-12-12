<script lang="ts">
  // The phone's inspector (decision 0010 section 6.1): a structured form, one section per
  // screen, with Next and Back, ending in a summary of every field changed before it joins
  // the draft.
  import Button from "../components/Button.svelte";
  import Field from "../components/Field.svelte";
  import { t } from "../i18n/index.ts";

  interface StepField {
    id: string;
    label: string;
    value: string;
    help?: string;
    mono?: boolean;
  }

  interface Step {
    id: string;
    title: string;
    fields: StepField[];
  }

  interface Props {
    steps: Step[];
    onsubmit?: (changes: Record<string, string>) => void;
  }

  let { steps, onsubmit }: Props = $props();
  const id = $props.id();

  const fields = $derived(steps.flatMap((s) => s.fields));
  // The form's own copy of the values: edited here, compared with the steps' values below.
  let values = $state<Record<string, string>>({});
  let index = $state(0);
  $effect.pre(() => {
    for (const field of fields) if (!(field.id in values)) values[field.id] = field.value;
  });

  const step = $derived(steps[index]);
  const changed = $derived(fields.filter((f) => f.id in values && values[f.id] !== f.value));
  const changes = $derived(Object.fromEntries(changed.map((f) => [f.id, values[f.id] ?? ""])));
</script>

<form
  class="step-form"
  onsubmit={(event) => {
    event.preventDefault();
    onsubmit?.(changes);
  }}
>
  {#if step}
    <p class="progress">{t("step.progress", { step: index + 1, total: steps.length })}</p>
    <h2>{step.title}</h2>
    <div class="fields">
      {#each step.fields as field (field.id)}
        <Field label={field.label} bind:value={values[field.id]} help={field.help} mono={field.mono} />
      {/each}
    </div>
  {:else}
    <section class="summary" aria-labelledby="{id}-changes">
      <p class="progress">{t("step.review")}</p>
      <h2 id="{id}-changes">{t("step.changes")}</h2>
      {#if changed.length === 0}
        <p class="muted">{t("step.noChanges")}</p>
      {:else}
        <dl>
          {#each changed as field (field.id)}
            <div class="change">
              <dt>{field.label}</dt>
              <dd>
                <span class="visually-hidden">{t("step.before")}</span><del class="mono">{field.value}</del>
                <span aria-hidden="true">→</span>
                <span class="visually-hidden">{t("step.after")}</span><ins class="mono">{values[field.id]}</ins>
              </dd>
            </div>
          {/each}
        </dl>
      {/if}
    </section>
  {/if}
  <div class="actions">
    <Button label={t("step.back")} disabled={index === 0} onclick={() => (index -= 1)} />
    {#if step}
      <Button label={t("step.next")} variant="primary" onclick={() => (index += 1)} />
    {:else}
      <Button
        type="submit"
        variant="primary"
        label={t("step.submit", { count: changed.length })}
        disabled={changed.length === 0}
      />
    {/if}
  </div>
</form>

<style>
  .step-form {
    display: grid;
    gap: var(--space-4);
    max-inline-size: var(--measure);
  }
  .progress {
    margin: 0;
    color: var(--color-text-muted);
    font-size: var(--font-size-caption);
  }
  h2 {
    margin: 0;
    font-size: var(--font-size-section);
    font-weight: var(--weight-medium);
    line-height: var(--leading-tight);
  }
  .fields,
  .summary,
  dl {
    display: grid;
    gap: var(--space-3);
    margin: 0;
  }
  .change {
    display: grid;
    gap: var(--space-1);
    padding: var(--space-2) var(--space-3);
    border-inline-start: var(--line-focus) solid var(--color-info);
    background: var(--color-diff-change);
  }
  dt {
    font-weight: var(--weight-medium);
  }
  dd {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin: 0;
  }
  del {
    color: var(--color-text-muted);
  }
  ins {
    text-decoration: none;
  }
  .muted {
    margin: 0;
    color: var(--color-text-muted);
  }
  .actions {
    display: flex;
    justify-content: space-between;
    gap: var(--space-2);
  }
</style>
