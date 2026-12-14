use ash::{Entry, vk};

pub(super) fn hardware_gpu_available() -> bool {
    // Dawn can select software Vulkan when there is no hardware device.
    // SAFETY: The loader outlives the instance and no Vulkan handles escape.
    unsafe {
        let Ok(entry) = Entry::load() else {
            return false;
        };
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_1);
        let create_info = vk::InstanceCreateInfo::default().application_info(&app);
        let Ok(instance) = entry.create_instance(&create_info, None) else {
            return false;
        };
        let available = instance.enumerate_physical_devices().is_ok_and(|devices| {
            devices.into_iter().any(|device| {
                let kind = instance.get_physical_device_properties(device).device_type;
                matches!(
                    kind,
                    vk::PhysicalDeviceType::DISCRETE_GPU
                        | vk::PhysicalDeviceType::INTEGRATED_GPU
                        | vk::PhysicalDeviceType::VIRTUAL_GPU
                )
            })
        });
        instance.destroy_instance(None);
        available
    }
}
