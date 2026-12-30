<script lang="ts">
// 图标组件：按 icons.ts 中的静态形状渲染 SVG，不使用 v-html。
import { defineComponent, h } from "vue";
import { ICONS } from "../../utils/icons";

export default defineComponent({
  name: "TlIcon",
  inheritAttrs: false,
  props: {
    name: { type: String, required: true },
  },
  setup(props, { attrs }) {
    return () => {
      const shapes = ICONS[props.name] ?? [];
      const cls = (attrs as Record<string, unknown>).class;
      return h(
        "svg",
        {
          ...attrs,
          class: cls ? ["ic", cls] : "ic",
          viewBox: "0 0 24 24",
          "aria-hidden": "true",
        },
        shapes.map(([tag, a]) => h(tag, { ...a })),
      );
    };
  },
});
</script>
