import en from "../../shared/messages/en.json";

function counted(template: string) {
  return (count: number) => template.replaceAll("{count}", String(count));
}

export const msg = {
  ...en,
  shared_count: counted(en.shared_count),
  save_count: counted(en.save_count),
};
