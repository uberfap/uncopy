<script lang="ts">
  import {Palette} from "@lucide/svelte";
  let {ink,onchange}:{ink:boolean;onchange:()=>void}=$props();
  const next=$derived(ink?"Switch to Original palette":"Switch to Blue Ink palette");
</script>
<button title={next} aria-label={next} aria-pressed={ink} onclick={onchange}>
  <Palette size={18}/>
</button>
