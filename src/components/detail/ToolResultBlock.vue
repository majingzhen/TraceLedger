<script setup lang="ts">
// 工具结果块：默认展开，失败红色描边；超 2000 字符截断可展开；非字符串按 JSON 着色。
import { computed, ref } from "vue";
import type { Step } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import { highlightJson, plainLines, prettyJsonValue, type JsonLine } from "../../utils/jsonHighlight";

const props = defineProps<{ result: Step }>();

const expanded = ref(false);
const isError = computed(() => props.result.is_error === true);

const isPlain = computed(() => typeof props.result.result === "string");
const fullText = computed(() => {
  const v = props.result.result;
  if (v === undefined || v === null) return "";
  return typeof v === "string" ? v : prettyJsonValue(v);
});
const totalChars = computed(() => fullText.value.length);

const fullLines = computed<JsonLine[]>(() => {
  const v = props.result.result;
  if (v === undefined || v === null) return [];
  if (typeof v === "string") return plainLines(v);
  return highlightJson(v);
});

const shownLines = computed<JsonLine[]>(() => {
  if (expanded.value || props.result.result == null) return fullLines.value;
  if (typeof props.result.result === "string") {
    if (props.result.result.length <= 2000) return fullLines.value;
    return plainLines(props.result.result.slice(0, 2000));
  }
  // 非字符串：按行累计字符数截断到 2000 字符内
  const out: JsonLine[] = [];
  let acc = 0;
  for (const line of fullLines.value) {
    if (acc + line.text.length + 1 > 2000) break;
    out.push(line);
    acc += line.text.length + 1;
  }
  return out.length > 0 ? out : fullLines.value.slice(0, 1);
});

const truncated = computed(
  () => !expanded.value && props.result.result != null && totalChars.value > 2000,
);
</script>

<template>
  <details class="result-details" :class="{ err: isError }" open>
    <summary class="tool-res">
      <TlIcon name="chev-d" class="chev" />查看结果（{{ totalChars }} 字符）<span v-if="isError" class="tag">失败</span>
    </summary>
    <pre class="code" :class="{ err: isError }"><div v-for="(line, i) in shownLines" :key="i" class="code-line"><span v-for="(tok, j) in line.tokens" :key="j" :class="tok.cls">{{ tok.text }}</span></div></pre>
    <div v-if="truncated" class="result-more">
      <button type="button" class="expand-btn" @click="expanded = true">
        展开全部（共 {{ totalChars }} 字符）
      </button>
      <span v-if="isPlain" class="sr-only">纯文本结果</span>
    </div>
  </details>
</template>
