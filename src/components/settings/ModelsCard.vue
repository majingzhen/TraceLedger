<script setup lang="ts">
import { computed, onMounted, ref, shallowRef } from "vue";
import * as api from "../../api";
import {
  isLoopback, MODEL_POLICIES, MODEL_PURPOSES, toApiError,
  type CredentialRef, type ModelPolicy, type ModelPurpose, type ModelService, type ModelServiceEdit, type ModelSettings,
} from "../../api/types";
import TlButton from "../ui/TlButton.vue";
import TlIcon from "../ui/TlIcon.vue";
import TlModal from "../ui/TlModal.vue";

const settings = shallowRef<ModelSettings>();
const busy = ref(false);
const error = ref("");
const dialog = ref<"service" | "credential" | "delete">();
const current = shallowRef<ModelService>();
const credential = shallowRef<CredentialRef>();
const service = ref<ModelServiceEdit>(newService());
const purposes = ref<ModelPurpose[]>([]);
const alias = ref("");
const session = ref(false);
const keyInput = ref<HTMLInputElement>();
const keyEntered = ref(false);
const choices = computed(() => dialog.value === "service"
  ? Object.keys(MODEL_PURPOSES) as ModelPurpose[] : current.value?.purposes ?? []);
const canSave = computed(() => {
  if (busy.value || !purposes.value.length) return false;
  if (dialog.value === "credential") return !!alias.value.trim() && keyEntered.value;
  return !!(service.value.name.trim() && service.value.base_url.trim() && service.value.model.trim());
});
const title = computed(() => {
  if (dialog.value === "delete") return "删除凭据";
  if (dialog.value === "service") return current.value ? "编辑模型服务" : "添加模型服务";
  return credential.value ? "替换凭据" : "添加凭据";
});

function newService(): ModelServiceEdit {
  return { service_id: null, version: 0, name: "", protocol: "openai", base_url: "", model: "", purposes: [] };
}

function editService(item?: ModelService) {
  error.value = "";
  current.value = item;
  service.value = item ? {
    service_id: item.service_id, version: item.version, name: item.name, protocol: item.protocol,
    base_url: item.base_url, model: item.model, purposes: [...item.purposes],
  } : newService();
  purposes.value = service.value.purposes;
  dialog.value = "service";
}

function editCredential(item: ModelService, previous?: CredentialRef, remove = false) {
  error.value = "";
  current.value = item;
  credential.value = previous;
  alias.value = previous?.alias ?? "";
  session.value = previous?.session_only ?? false;
  purposes.value = [...(previous?.purposes ?? (item.purposes.includes("capture") ? item.purposes : []))];
  dialog.value = remove ? "delete" : "credential";
}

function toggle(purpose: ModelPurpose) {
  if (purposes.value.includes(purpose)) purposes.value = purposes.value.filter((item) => item !== purpose);
  else if (purpose === "capture" || purposes.value.includes("capture")) purposes.value = [purpose];
  else purposes.value.push(purpose);
}

function clearKey() {
  if (keyInput.value) keyInput.value.value = "";
  keyEntered.value = false;
}

function close() {
  clearKey();
  error.value = "";
  dialog.value = undefined;
}

async function update(action: () => Promise<ModelSettings>) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    settings.value = await action();
    close();
  } catch (err) {
    error.value = dialog.value === "credential"
      ? "凭据保存失败。请检查服务和用途，系统凭据库不可用时可勾选「仅本次使用」并重新输入密钥。"
      : toApiError(err).message;
  } finally {
    busy.value = false;
  }
}

function setPolicy(event: Event) {
  const select = event.target as HTMLSelectElement;
  const policy = select.value as ModelPolicy;
  select.value = settings.value!.policy;
  return update(() => api.setModelPolicy(policy));
}

function save() {
  if (!canSave.value) return;
  if (dialog.value === "service") {
    return update(() => api.saveModelService({ ...service.value, purposes: [...purposes.value] }));
  }
  const item = current.value;
  if (!item || !keyInput.value) return;
  return update(() => {
    const pending = api.storeCredential({
      credential_id: credential.value?.credential_id ?? null, service_id: item.service_id, service_version: item.version,
      alias: alias.value.trim(), purposes: [...purposes.value], session_only: session.value,
    }, keyInput.value!.value);
    clearKey();
    return pending;
  });
}

function removeCredential() {
  if (credential.value) void update(() => api.deleteCredential(credential.value!.credential_id));
}

onMounted(() => update(api.listModelServices));
</script>

<template>
  <section class="card set-card models" data-testid="models-card">
    <div class="set-head">
      <TlIcon name="lock" /><h3>模型服务与凭据</h3>
      <span>保存配置只在本机进行</span>
    </div>
    <div v-if="error && !dialog" role="alert" class="line field-err">
      {{ error }} <TlButton size="sm" :disabled="busy" @click="update(api.listModelServices)">重新加载</TlButton>
    </div>
    <template v-if="settings">
      <p v-if="settings.pending_removals" role="status" class="field-err">旧凭据已停用。系统凭据库暂时无法清理，重新打开设置时将重试。</p>
      <div class="line">
        <label>全局策略
          <select class="input" data-testid="model-policy" :value="settings.policy" :disabled="busy" @change="setPolicy">
            <option v-for="(name, policy) in MODEL_POLICIES" :key="policy" :value="policy">{{ name }}</option>
          </select>
        </label>
        <TlButton size="sm" class="end" variant="tint" :disabled="busy" data-testid="model-add-service" @click="editService()">添加模型服务</TlButton>
      </div>
      <div v-for="item in settings.services" :key="item.service_id" class="line">
        <div class="meta">
          <strong>{{ item.name }} · {{ item.model }}</strong>
          <p>{{ item.protocol === 'ollama' ? 'Ollama' : 'OpenAI 兼容' }} · {{ item.purposes.map(p => MODEL_PURPOSES[p]).join('、') }}</p>
          <p>{{ item.destination }}</p>
          <p v-if="item.protocol === 'ollama' && !item.purposes.includes('capture')">{{ item.local_verified ? '已核验本机推理，仅限本机模式会在发送前复核' : '尚未核验本机推理，按外部服务处理' }}</p>
        </div>
        <TlButton v-if="item.protocol === 'ollama' && !item.purposes.includes('capture') && isLoopback(item.base_url)" size="sm" :disabled="busy" data-testid="model-verify"
          @click="update(() => api.verifyLocalModel(item.service_id, item.version))">核验本机 Ollama</TlButton>
        <TlButton variant="ghost" size="sm" :disabled="busy" data-testid="model-edit-service" @click="editService(item)">编辑服务</TlButton>
        <TlButton size="sm" :disabled="busy" data-testid="model-add-credential" @click="editCredential(item)">添加凭据</TlButton>
        <div v-for="entry in settings.credentials.filter(c => c.service_id === item.service_id)" :key="entry.credential_id" class="credential">
          <div class="meta">{{ entry.alias }}　••••　{{ entry.session_only ? '仅本次' : '系统凭据库' }} · {{ entry.purposes.map(p => MODEL_PURPOSES[p]).join('、') }}</div>
          <TlButton size="sm" variant="ghost" :disabled="busy" data-testid="model-replace-credential" @click="editCredential(item, entry)">替换</TlButton>
          <TlButton size="sm" variant="ghost" :disabled="busy" data-testid="model-delete-credential" @click="editCredential(item, entry, true)">删除</TlButton>
        </div>
      </div>
    </template>
    <TlModal :open="!!dialog" :title="title" width="520px" @close="!busy && close()">
      <p v-if="dialog === 'delete'">确定删除「{{ current?.name }}」的凭据「{{ credential?.alias }}」？使用该凭据的预览将失效。</p>
      <fieldset v-else class="editor" :disabled="busy">
        <template v-if="dialog === 'service'">
          <label>服务名称<input v-model.trim="service.name" class="input" data-testid="model-name" /></label>
          <label>协议<select v-model="service.protocol" class="input" data-testid="model-protocol">
            <option value="openai">OpenAI 兼容</option><option value="ollama">Ollama</option>
          </select></label>
          <label class="wide">服务基础地址<input v-model.trim="service.base_url" type="url" class="input" data-testid="model-base-url" placeholder="远程服务使用 HTTPS，地址中请勿填写密钥" /></label>
          <label class="wide">模型 ID<input v-model.trim="service.model" class="input" data-testid="model-id" placeholder="填写服务商提供的模型名称" /></label>
          <p v-if="current" class="wide field-hint warn">保存会更新服务版本，旧凭据和预览失效，需要重新添加凭据。</p>
        </template>
        <template v-else>
          <p class="wide">{{ current?.name }} · {{ current?.destination }}</p>
          <label>凭据别名<input v-model="alias" class="input" autocomplete="off" data-testid="model-alias" /></label>
          <label>API Key<input ref="keyInput" type="password" autocomplete="new-password" class="input" data-testid="model-key"
            @input="keyEntered = !!keyInput?.value.trim()" /></label>
          <label class="wide"><input v-model="session" type="checkbox" data-testid="model-session" />仅本次使用（退出即失效）。默认存入系统凭据库。</label>
        </template>
        <div class="wide">允许用途 · 甲方采集需单独配置</div>
        <div class="wide choices">
          <label v-for="purpose in choices" :key="purpose">
            <input type="checkbox" :data-testid="'model-purpose-' + purpose" :checked="purposes.includes(purpose)" @change="toggle(purpose)" />{{ MODEL_PURPOSES[purpose] }}
          </label>
        </div>
      </fieldset>
      <p v-if="error" role="alert" class="field-err">{{ error }}</p>
      <template #footer>
        <TlButton :disabled="busy" @click="close">取消</TlButton>
        <TlButton v-if="dialog === 'delete'" :disabled="busy" data-testid="model-confirm-delete" @click="removeCredential">确认删除</TlButton>
        <TlButton v-else variant="primary" :disabled="!canSave" :data-testid="'model-save-' + dialog" @click="save">保存</TlButton>
      </template>
    </TlModal>
  </section>
</template>

<style scoped>
.models { overflow-wrap: anywhere; }
.line, .credential, .choices { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 12px; }
.line { margin: 0 20px; padding: 12px 0; border-top: 1px solid var(--line); }
.line select { width: auto; margin-left: 8px; padding-block: 6px; }
.end { margin-left: auto; }
.credential { width: 100%; padding-left: 12px; border-left: 2px solid var(--line-strong); }
.meta { flex: 1 1 180px; color: var(--ink-2); font-size: 12px; }
.meta strong { font-size: 13px; color: var(--ink); }
.editor { min-width: 0; padding: 0; border: 0; margin: 0; display: grid; gap: 12px; grid-template-columns: repeat(2, minmax(0, 1fr)); }
.editor .input { display: block; margin-top: 4px; }
.wide { grid-column: 1 / -1; }
input[type=checkbox] { vertical-align: middle; margin: 0 5px 2px 0; accent-color: var(--accent); }
option { background: var(--bg-card); }
@media (max-width: 540px) {
  .editor { grid-template-columns: minmax(0, 1fr); }
}
</style>
