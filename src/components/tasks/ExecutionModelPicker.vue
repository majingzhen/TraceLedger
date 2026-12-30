<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, watch } from "vue";
import { listModelServices } from "../../api";
import { MODEL_PURPOSES, toApiError, type ExecutionModel, type ModelSettings } from "../../api/types";
import { useTasksStore } from "../../stores/tasks";
import TlButton from "../ui/TlButton.vue";

const props = defineProps<{ purpose: "capture" | "evaluate" }>();
const model = defineModel<ExecutionModel | null>({ required: true });
const store = useTasksStore();
const settings = shallowRef<ModelSettings>();
const error = ref("");
const serviceId = ref("");
const credentialId = ref("");
const label = MODEL_PURPOSES[props.purpose];
const taskPolicy = computed(() => store.task?.model_policy);
const policies = computed(() => [settings.value?.policy, taskPolicy.value]);
const services = computed(() => settings.value?.services.filter((item) => item.protocol === "openai"
  && item.destination.endsWith("/chat/completions") && item.purposes.includes(props.purpose)
  && !policies.value.includes("manual") && (!policies.value.includes("local") || item.local_verified)) ?? []);
const service = computed(() => services.value.find((item) => item.service_id === serviceId.value));
const destination = computed(() => props.purpose === "capture"
  ? service.value?.destination.replace(/\/chat\/completions$/, "/responses") : service.value?.destination);
const credentials = computed(() => settings.value?.credentials.filter((item) => item.service_id === serviceId.value
  && item.service_version === service.value?.version && item.purposes.length === 1 && item.purposes[0] === props.purpose) ?? []);
const invalidModel = computed(() => props.purpose === "evaluate" && service.value && !/^[\w.:-]+$/.test(service.value.model));

watch(services, (list) => { serviceId.value = list.length === 1 ? list[0].service_id : ""; });
watch(credentials, (list) => { credentialId.value = list.length === 1 ? list[0].credential_id : ""; });
watch([service, credentialId, credentials], () => {
  const selected = service.value;
  const valid = credentials.value.some((entry) => entry.credential_id === credentialId.value);
  model.value = selected && valid && !invalidModel.value ? {
    service_id: selected.service_id, service_version: selected.version, model: selected.model, credential_id: credentialId.value,
  } : null;
});

async function load() {
  error.value = "";
  model.value = null;
  settings.value = undefined;
  try {
    settings.value = await listModelServices();
  } catch (raw) {
    error.value = toApiError(raw).message;
  }
}

onMounted(load);
</script>

<template>
  <div v-if="error" class="callout err" role="alert">
    {{ error }} <TlButton size="sm" @click="load">重试</TlButton>
  </div>
  <p v-else-if="!settings" class="wiz-d">正在读取{{ label }}配置…</p>
  <p v-else-if="policies.includes('manual')" class="callout">
    {{ settings.policy === 'manual' ? '全局策略为纯手动，请在「设置」中允许指定服务。' : '任务策略为纯手动，请在「拟写任务草稿」中调整任务策略。' }}
  </p>
  <p v-else-if="!services.length" class="callout">
    {{ policies.includes('local') ? '当前策略仅允许已核验的本机模型。' : '' }}
    请在「设置」中添加{{ label }}用途的 OpenAI 兼容服务，需支持 {{ purpose === 'capture' ? 'Responses API' : 'Chat Completions' }}。
  </p>
  <template v-else>
    <div class="choices">
      <label class="field">
        <span class="field-label">{{ label }}服务与模型</span>
        <select v-model="serviceId" class="input" :data-testid="purpose + '-service'">
          <option value="" disabled>选择服务和模型</option>
          <option v-for="entry in services" :key="entry.service_id" :value="entry.service_id">{{ entry.name }} · {{ entry.model }}</option>
        </select>
      </label>
      <label class="field">
        <span class="field-label">{{ label }}专用凭据</span>
        <select v-model="credentialId" class="input" :disabled="!credentials.length" :data-testid="purpose + '-credential'">
          <option value="" disabled>选择凭据</option>
          <option v-for="entry in credentials" :key="entry.credential_id" :value="entry.credential_id">{{ entry.alias }}</option>
        </select>
      </label>
    </div>
    <p v-if="destination" class="wiz-d">接收地址　{{ destination }}</p>
    <p v-if="service && !credentials.length" class="callout">请在「设置」中为此服务添加仅限{{ label }}的专用凭据。</p>
    <p v-if="invalidModel" class="callout">评测模型只填写名称，例如 gpt-4o-mini。请在「设置」中修改。</p>
  </template>
</template>

<style scoped>
.choices { display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr)); gap: 12px; margin-top: 14px; }
.field { margin: 0; min-width: 0; }
option { background: var(--bg-card); }
</style>
