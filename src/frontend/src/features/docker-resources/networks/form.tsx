import { Network, Globe, Lock, Plug, Settings2, SlidersHorizontal, Tags, Type } from 'lucide-react';
import { useMemo, useState } from 'react';
import { useNavigate } from 'react-router';
import { toast } from 'sonner';
import { useMutate } from '@/lib/hooks';
import { usePlatformContext } from '@/lib/context/app-context';
import { Constants } from '@/lib/constants';

import {
  FieldSegmentedControl,
  FormShell,
  defineSection,
  defineField,
  defineGroupField,
  FieldInput,
  FieldSelect,
  FieldSwitch,
} from '@/components/custom/form-builder';
import { KeyValuePairInput, KVPair } from '@/components/custom/key-value-pair-input';

import { CreateNetworkInput, RuntimeIpamConfig, PlatformType } from '@/api/generated/api.types';

type CreateNetworkFormInput = Omit<
  CreateNetworkInput,
  'platformId' | 'scope' | 'configOnly' | 'labels' | 'options' | 'ipam'
> & {
  scope: 'local' | 'swarm';
  labels: KVPair[];
  options: KVPair[];
  ipam: {
    driver: string;
    config: Partial<RuntimeIpamConfig>[];
  };
};

const DRIVER_OPTIONS = {
  local: [
    { value: 'bridge', label: 'Bridge' },
    { value: 'ipvlan', label: 'Ipvlan' },
    { value: 'macvlan', label: 'Macvlan' },
  ],
  swarm: [{ value: 'overlay', label: 'Overlay' }],
} as const;

const REGEX = {
  ipv4Cidr: /^(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(\.(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}\/([0-9]|[1-2][0-9]|3[0-2])$/,
  ipv4: /^(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(\.(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}$/,
  ipv6Cidr:
    /^(([0-9a-fA-F]{1,4}:){7}[0-9a-fA-F]{1,4}|([0-9a-fA-F]{1,4}:){1,7}:|:(:[0-9a-fA-F]{1,4}){1,7}|([0-9a-fA-F]{1,4}:){1,6}(:[0-9a-fA-F]{1,4}){1}|([0-9a-fA-F]{1,4}:){1,5}(:[0-9a-fA-F]{1,4}){2}|([0-9a-fA-F]{1,4}:){1,4}(:[0-9a-fA-F]{1,4}){3}|([0-9a-fA-F]{1,4}:){1,3}(:[0-9a-fA-F]{1,4}){4}|([0-9a-fA-F]{1,4}:){1,2}(:[0-9a-fA-F]{1,4}){5}|([0-9a-fA-F]{1,4}:){1}(:[0-9a-fA-F]{1,4}){6}|:((:[0-9a-fA-F]{1,4}){1,7}|:))\/(12[0-8]|1[01][0-9]|[1-9]?[0-9])$/,
  ipv6: /^([a-fA-F0-9:]+:+)+[a-fA-F0-9]+$/,
};

function ipConfiguration(version: 'IPv4' | 'IPv6', enabled?: boolean | null) {
  const ipv4 = version === 'IPv4';
  const index = ipv4 ? 0 : 1;
  const toggle = ipv4 ? 'enableIPv4' : 'enableIPv6';
  const cidr = ipv4 ? REGEX.ipv4Cidr : REGEX.ipv6Cidr;
  const address = ipv4 ? REGEX.ipv4 : REGEX.ipv6;
  function addressField(key: 'subnet' | 'gateway' | 'ipRange', label: string, example: string, pattern: RegExp) {
    return defineField<CreateNetworkFormInput, any>({
      key: `ipam.config.${index}.${key}`,
      label: `${version} ${label}`,
      validate: (v) =>
        v && !pattern.test(v.trim()) ? `Invalid ${version} ${label.toLowerCase()} (e.g. ${example})` : null,
      render: (value, set) => (
        <FieldInput
          value={value}
          placeholder={`e.g. ${example}`}
          onChange={(v) =>
            set((prev) => {
              const config = [...(prev.ipam?.config ?? [])];
              config[index] = { ...config[index], [key]: v };
              return { ipam: { driver: prev.ipam?.driver ?? 'default', config } };
            })
          }
        />
      ),
    });
  }
  return defineGroupField<CreateNetworkFormInput>({
    id: version.toLowerCase(),
    navigation: { icon: Network },
    label: `${version} Configuration`,
    items: [
      defineField({
        key: toggle,
        label: `Enable ${version}`,

        render: (value, set) => <FieldSwitch id={toggle} checked={!!value} onChange={(v) => set({ [toggle]: v })} />,
      }),
      ...(enabled
        ? [
            addressField('subnet', 'Subnet', ipv4 ? '192.168.1.0/24' : 'fd00::/64', cidr),
            addressField('gateway', 'Gateway', ipv4 ? '192.168.1.1' : 'fd00::1', address),
            addressField('ipRange', 'Range', ipv4 ? '192.168.1.0/25' : 'fd00::/64', cidr),
          ]
        : []),
    ],
  });
}

export default function AddNetwork({ mode }: { mode: 'add' | 'edit' }) {
  const navigate = useNavigate();
  const { currentPlatform } = usePlatformContext();
  const { mutateAsync, isPending } = useMutate('createNetwork');
  const isSwarmPlatform = currentPlatform?.type === PlatformType.DockerSwarm;
  const defaultScope = isSwarmPlatform ? 'swarm' : 'local';

  const defaultValues: CreateNetworkFormInput = {
    name: '',
    driver: isSwarmPlatform ? 'overlay' : 'bridge',
    scope: defaultScope,
    enableIPv4: true,
    enableIPv6: false,
    internal: false,
    attachable: false,
    ingress: false,
    labels: [],
    options: [],
    ipam: {
      driver: 'default',
      config: [{}, {}],
    },
  };

  const [update, setUpdate] = useState<Partial<CreateNetworkFormInput>>(defaultValues);
  const original = defaultValues;

  const merged = useMemo(() => {
    return { ...original, ...update, ipam: { ...original.ipam, ...update.ipam } } as CreateNetworkFormInput;
  }, [original, update]);

  const onSave = async (formValues: CreateNetworkFormInput) => {
    if (!formValues.enableIPv4 && !formValues.enableIPv6) {
      toast.error('At least one of IPv4 or IPv6 must be enabled.');
      return;
    }

    const optionsObj = Object.fromEntries((formValues.options ?? []).map(({ key, value }) => [key, value]));
    const labelsObj = Object.fromEntries((formValues.labels ?? []).map(({ key, value }) => [key, value]));

    const ipamConfig = [
      formValues.enableIPv4 && formValues.ipam?.config?.[0] ? formValues.ipam.config[0] : {},
      formValues.enableIPv6 && formValues.ipam?.config?.[1] ? formValues.ipam.config[1] : {},
    ];

    const payload: CreateNetworkInput = {
      ...formValues,
      platformId: currentPlatform?.id ?? '',
      configOnly: false,
      labels: labelsObj,
      options: optionsObj,
      ipam: {
        driver: formValues.ipam?.driver ?? 'default',
        config: ipamConfig as RuntimeIpamConfig[],
      },
    };

    const result = await mutateAsync({ data: payload });

    if (result?.data) {
      toast.success(`Network created (ID: ${result.data.id})`);
      navigate(`/platforms/${currentPlatform?.id}/networks`);
    }
  };

  const schema = {
    basic: defineSection<CreateNetworkFormInput>({
      title: 'Basic Configuration',
      items: [
        defineField({
          key: 'name',
          navigation: { icon: Type },
          label: 'Name',
          inlineDescription: true,
          description: 'Use at least 4 characters.',
          required: true,
          validate: (v) =>
            !new RegExp(Constants.validNameIdentifier).test(v)
              ? 'Must be a valid name'
              : v && v.length < 4
                ? 'Name must be at least 4 characters.'
                : null,
          render: (value, set) => (
            <FieldInput placeholder="e.g. my-network" value={value ?? ''} onChange={(v) => set({ name: v })} />
          ),
        }),
        ...(isSwarmPlatform
          ? [
              defineField<CreateNetworkFormInput>({
                key: 'scope',
                navigation: { icon: Globe },
                label: 'Scope',
                inlineDescription: true,
                description: 'Swarm spans the cluster. Local networks stay on this manager.',
                required: true,
                render: (value, set) => (
                  <FieldSegmentedControl
                    onChange={(scope: 'local' | 'swarm') =>
                      set({ scope, driver: scope === 'swarm' ? 'overlay' : 'bridge' })
                    }
                    value={value}
                    placeholder="Select network scope"
                    options={[
                      { value: 'swarm', label: 'Swarm' },
                      { value: 'local', label: 'Local manager' },
                    ]}
                  />
                ),
              }),
            ]
          : []),
        defineField({
          key: 'driver',
          navigation: { icon: Settings2 },
          label: 'Driver',
          inlineDescription: true,
          description: 'Network driver for this scope.',
          required: true,
          render: (value, set) => (
            <FieldSelect
              onChange={(driver) => set({ driver })}
              value={value}
              placeholder="Select driver"
              options={[...DRIVER_OPTIONS[merged.scope]]}
            />
          ),
        }),
      ],
    }),
    advanced: defineSection<CreateNetworkFormInput>({
      title: 'Advanced (Optional)',
      items: [
        ipConfiguration('IPv4', merged.enableIPv4),
        ipConfiguration('IPv6', merged.enableIPv6),
        defineField({
          key: 'labels',
          navigation: { icon: Tags },
          label: 'Labels',
          inlineDescription: true,
          description: 'User-defined key/value metadata.',
          render: (value, set) => (
            <KeyValuePairInput
              value={value ?? []}
              onChange={(next) => set({ labels: next })}
              addButtonLabel="Add label"
              keyPlaceHolder="com.example.foo"
              valuePlaceHolder="bar"
            />
          ),
        }),
        defineField({
          key: 'options',
          navigation: { icon: SlidersHorizontal },
          label: 'Driver Options',
          inlineDescription: true,
          description: 'Network specific options to be used by the drivers.',
          render: (value, set) => (
            <KeyValuePairInput
              value={value ?? []}
              onChange={(next) => set({ options: next })}
              addButtonLabel="Add driver option"
            />
          ),
        }),
        defineField({
          key: 'internal',
          navigation: { icon: Lock },
          label: 'Internal',
          inlineDescription: true,
          description: 'Restrict external access to and from this network.',
          render: (value, set) => (
            <FieldSwitch id="internalNetwork" checked={!!value} onChange={(v) => set({ internal: v })} />
          ),
        }),
        defineField({
          key: 'attachable',
          navigation: { icon: Plug },
          label: 'Attachable',
          inlineDescription: true,
          description: 'Controls which types of containers can connect to an overlay network.',
          render: (value, set) => (
            <FieldSwitch id="attachableNetwork" checked={!!value} onChange={(v) => set({ attachable: v })} />
          ),
        }),
      ],
    }),
  };

  if (mode === 'edit') {
    return 'This resource does not allow editing';
  }

  return (
    <FormShell
      schema={schema}
      original={original}
      update={update}
      setUpdate={setUpdate}
      onSave={onSave}
      mode="add"
      draftKey={`network:new:${currentPlatform?.id}`}
      draftVersion={1}
      pending={isPending}
    />
  );
}
