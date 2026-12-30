<script setup lang="ts">
// 向导 5 步步骤器：已完成可点回退，当前实心蓝 + 光环，未来不可点；≤980 仅圆点。
import TlIcon from "../ui/TlIcon.vue";

const props = withDefaults(defineProps<{ step: number; locked?: boolean }>(), { locked: false });
const emit = defineEmits<{ (e: "go", step: number): void }>();

const STEPS = [
  { n: 1, label: "选会话" },
  { n: 2, label: "选档位" },
  { n: 3, label: "词表确认" },
  { n: 4, label: "预检" },
  { n: 5, label: "导出" },
];

function stateOf(n: number): "on" | "done" | "todo" {
  if (n === props.step) return "on";
  if (n < props.step) return "done";
  return "todo";
}

function clickStep(n: number): void {
  if (props.locked) return;
  if (n < props.step) emit("go", n);
}
</script>

<template>
  <div class="steps" aria-label="导出步骤" data-testid="wizard-stepper" role="list">
    <template v-for="(s, i) in STEPS" :key="s.n">
      <button
        type="button"
        class="step-i"
        :class="stateOf(s.n)"
        :disabled="s.n >= props.step || props.locked"
        :aria-label="`第 ${s.n} 步：${s.label}`"
        :aria-current="s.n === props.step ? 'step' : undefined"
        :data-step="s.n"
        :data-state="stateOf(s.n)"
        @click="clickStep(s.n)"
      >
        <span class="step-dot">
          <span class="num">{{ s.n }}</span>
          <TlIcon name="check" />
        </span>
        <span class="st-name">{{ s.label }}</span>
      </button>
      <div v-if="i < STEPS.length - 1" class="step-line" :class="{ done: props.step > s.n }" aria-hidden="true"></div>
    </template>
  </div>
</template>
